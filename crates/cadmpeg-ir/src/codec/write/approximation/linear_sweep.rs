// SPDX-License-Identifier: Apache-2.0
//! Carriers of surfaces swept along a fixed direction. Such a surface is
//! `S(u, v) = D(u) + v·d` for its moved directrix `D`, so it is exact at
//! degree one in `v` and needs a fit along `u` only.

use super::{
    keep_refusal, parameter, sample, Axis, Evaluate, FitBudget, FitEvaluation, Grid, SEED_PATCHES,
};
use crate::eval::decode::nurbs_curve_point_at;
use crate::eval::{nurbs_curve_parameter_domain, unchanged_chart_domain};
use crate::geometry::nurbs::{
    knots_nondecreasing, NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis,
    WeightedPole3,
};
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{CurveGeometry, ProceduralSurface, SolvedCurveGeometry};
use crate::ids::CurveId;
use crate::index::{ModelIndex, StandardIndex};
use crate::math::{Point3, Vector3};
use crate::scalar::FiniteReal;
use crate::units::FinitePoint3;

/// The sine of the angle below which a directrix chord lies along the sweep.
const EPS_PARALLEL: f64 = 1e-12;

/// How far, as a fraction of the knot domain width, a stated directrix interval
/// may stand past the domain and still lie in it.
const EPS_KNOT_DOMAIN: f64 = 1.0e-9;

/// A surface swept along `direction`: the point at `(u, v)` is the directrix
/// point at the carrier parameter of `u`, moved by `v` times `direction`.
pub(super) struct LinearSweep<'ir> {
    /// The directrix where it is a stored open spline that no construction
    /// replaces.
    spline: Option<&'ir NurbsCurve>,
    direction: Vector3,
    carrier: Carrier,
}

/// How the surface parameter `u` maps onto the directrix parameter, as the
/// model evaluator maps it for a directrix that is not a line.
#[derive(Clone, Copy)]
enum Carrier {
    /// The directrix parameter is `u`, or `-u` where `reversed`, and `u` has a
    /// point only inside `domain` where one is stated.
    Identity {
        domain: Option<[f64; 2]>,
        reversed: bool,
    },
    /// `u` in `surface` maps affinely onto `directrix`, end to end, and then
    /// negates where `reversed`.
    Affine {
        surface: [f64; 2],
        directrix: [f64; 2],
        reversed: bool,
    },
    /// The map is not one this module states; the carrier is sampled.
    Unstated,
}

impl Carrier {
    fn reversed(self) -> bool {
        match self {
            Self::Identity { reversed, .. } | Self::Affine { reversed, .. } => reversed,
            Self::Unstated => false,
        }
    }

    /// The `u` interval outside which the evaluator states no point.
    fn domain(self) -> Option<[f64; 2]> {
        match self {
            Self::Identity { domain, .. } => domain,
            Self::Affine { surface, .. } => Some(surface),
            Self::Unstated => None,
        }
    }

    /// The directrix parameter of `u`, computed as the evaluator computes it.
    fn forward(self, u: f64) -> Option<f64> {
        let parameter = match self {
            Self::Identity { .. } => u,
            Self::Affine {
                surface, directrix, ..
            } => {
                let derivative = (directrix[1] - directrix[0]) / (surface[1] - surface[0]);
                (u - surface[0]).mul_add(derivative, directrix[0])
            }
            Self::Unstated => return None,
        };
        let parameter = if self.reversed() {
            -parameter
        } else {
            parameter
        };
        parameter.is_finite().then_some(parameter)
    }

    /// The surface parameter of the directrix parameter `t`. The ends of an
    /// affine map's interval map back exactly.
    fn backward(self, t: f64) -> Option<f64> {
        let t = if self.reversed() { -t } else { t };
        let u = match self {
            Self::Identity { .. } => t,
            Self::Affine {
                surface, directrix, ..
            } => parameter(surface, (t - directrix[0]) / (directrix[1] - directrix[0])),
            Self::Unstated => return None,
        };
        u.is_finite().then_some(u)
    }
}

impl<'ir> LinearSweep<'ir> {
    /// The sweep of `procedural`, where it is an extrusion or a linear sweep.
    pub(super) fn of(index: &ModelIndex<'ir>, procedural: &'ir ProceduralSurface) -> Option<Self> {
        let spline = |directrix: &CurveId| -> Option<&'ir NurbsCurve> {
            if index
                .procedural_curves_for_curve(directrix.as_str(), StandardIndex)
                .is_some_and(|constructions| !constructions.is_empty())
            {
                return None;
            }
            match &index.curves(directrix.as_str(), StandardIndex)?.geometry {
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spline)) if !spline.periodic() => {
                    Some(spline)
                }
                _ => None,
            }
        };
        match procedural.definition() {
            ProceduralSurfaceDefinition::LinearSweep(sweep) => Some(Self {
                spline: spline(sweep.directrix()),
                direction: sweep.direction().get(),
                carrier: Carrier::Identity {
                    domain: None,
                    reversed: false,
                },
            }),
            ProceduralSurfaceDefinition::Extrusion(extrusion) => {
                let directrix_interval = extrusion
                    .parameter_interval()
                    .map(|interval| interval.finite_components().map(FiniteReal::get));
                let surface_interval = procedural.record_bounds().and_then(|bounds| {
                    let [Some(start), Some(end), _, _] = bounds.finite_values() else {
                        return None;
                    };
                    Some([start.get(), end.get()])
                });
                let reversed = extrusion
                    .revision_form()
                    .and_then(|form| form.flags.first())
                    .copied()
                    .unwrap_or(false);
                // With a revision form, record bounds inside the directrix
                // interval do not change its chart.
                let unchanged = extrusion
                    .revision_form()
                    .and(extrusion.parameter_interval())
                    .and_then(|stated| {
                        let [Some(start), Some(end), _, _] =
                            procedural.record_bounds()?.finite_values()
                        else {
                            return None;
                        };
                        unchanged_chart_domain(stated.finite_components(), Some([start, end]))
                    });
                let (directrix_interval, surface_interval) = match unchanged {
                    Some(domain) => (Some(domain.map(FiniteReal::get)), None),
                    None => (directrix_interval, surface_interval),
                };
                let increasing = |interval: [f64; 2]| interval[0] < interval[1];
                let carrier = match (directrix_interval, surface_interval) {
                    (Some(directrix), Some(surface))
                        if increasing(directrix)
                            && increasing(surface)
                            && (directrix[1] - directrix[0]).is_finite()
                            && (surface[1] - surface[0]).is_finite() =>
                    {
                        Carrier::Affine {
                            surface,
                            directrix,
                            reversed,
                        }
                    }
                    (Some(interval), None) | (None, Some(interval))
                        if increasing(interval) && (interval[1] - interval[0]).is_finite() =>
                    {
                        Carrier::Identity {
                            domain: Some(interval),
                            reversed,
                        }
                    }
                    (None, None) => Carrier::Identity {
                        domain: None,
                        reversed,
                    },
                    _ => Carrier::Unstated,
                };
                Some(Self {
                    spline: spline(extrusion.directrix()),
                    direction: extrusion.direction().get(),
                    carrier,
                })
            }
            _ => None,
        }
    }

    /// The degree-one-in-`v` carrier of the sweep over `ranges`: the moved
    /// directrix itself where it is a stored spline whose parameter map this
    /// module states, otherwise a cubic fit of `S(u, 0)` within `tolerance`.
    /// `u_breaks` are the carrier knots strictly inside `ranges[0]`.
    pub(super) fn fit(
        &self,
        [u_range, v_range]: [[f64; 2]; 2],
        u_breaks: &[f64],
        tolerance: f64,
        evaluation: &FitEvaluation<'_>,
        budget: &mut FitBudget,
        evaluate: &mut Evaluate<'_>,
    ) -> Option<NurbsSurface> {
        if v_range[0] >= v_range[1] || v_range.iter().any(|v| !v.is_finite()) {
            return None;
        }
        if let Some(moved) = self.moved_directrix(u_range) {
            if Self::agrees(&moved, u_range, tolerance, evaluation, budget, evaluate)? {
                let (degree, knots, poles, _) = moved.into_parts();
                return self.extrude(degree, knots.into_values(), poles, v_range, budget);
            }
        }
        let Grid {
            rows,
            knots: [knots, _],
        } = sample(
            [
                Axis::new(u_range, u_breaks, SEED_PATCHES)?,
                Axis::new([0.0, 1.0], &[], 1)?,
            ],
            true,
            tolerance,
            budget,
            evaluate,
        )?;
        let points = rows
            .into_iter()
            .map(|row| row.first().copied().and_then(FinitePoint3::new))
            .collect::<Option<Vec<_>>>()?;
        self.extrude(
            3,
            knots,
            NurbsPoles3::Polynomial { points },
            v_range,
            budget,
        )
    }

    /// The stored directrix spline as a spline in the surface parameter `u`,
    /// over a domain that holds `u_range`.
    fn moved_directrix(&self, u_range: [f64; 2]) -> Option<NurbsCurve> {
        let (carrier, directrix) = (self.carrier, self.spline?);
        if let Some(domain) = carrier.domain() {
            if u_range[0] < domain[0] || u_range[1] > domain[1] {
                return None;
            }
        }
        let [lower, upper] = nurbs_curve_parameter_domain(directrix)?.endpoints();
        for u in u_range {
            let t = carrier.forward(u)?;
            if t < lower || t > upper {
                return None;
            }
        }
        let moved = self.remapped()?;
        let [start, end] = nurbs_curve_parameter_domain(&moved)?.endpoints();
        (start <= u_range[0] && u_range[1] <= end).then_some(moved)
    }

    /// The whole stored directrix spline as a spline in the surface parameter
    /// `u`. `None` where the map is not stated, the stated interval leaves the
    /// spline, or the directrix is a line along the sweep, which sweeps no area.
    pub(super) fn exact_directrix(&self) -> Option<NurbsCurve> {
        let directrix = self.spline?;
        let [lower, upper] = nurbs_curve_parameter_domain(directrix)?.endpoints();
        // The stated interval on the directrix parameter, before any reversal.
        // It is compared as stored: mapping the interval's end forward can
        // round past the last knot.
        let stated = match self.carrier {
            Carrier::Identity {
                domain: Some(domain),
                reversed,
            } => Some(if reversed {
                [-domain[1], -domain[0]]
            } else {
                domain
            }),
            Carrier::Identity { domain: None, .. } => None,
            Carrier::Affine {
                directrix,
                reversed,
                ..
            } => Some(if reversed {
                [-directrix[1], -directrix[0]]
            } else {
                directrix
            }),
            Carrier::Unstated => return None,
        };
        // Rounding can put a stated end past its knot by a few ulps.
        let slack = EPS_KNOT_DOMAIN * (upper - lower).max(1.0);
        if stated.is_some_and(|[start, end]| start < lower - slack || end > upper + slack) {
            return None;
        }
        let moved = self.remapped()?;
        let points = moved.control_points();
        let first = points.first()?.get();
        let length = self.direction.norm();
        let sweeps_area = points.iter().any(|point| {
            let point = point.get();
            let chord = Vector3::new(point.x - first.x, point.y - first.y, point.z - first.z);
            chord.cross(self.direction).norm() > EPS_PARALLEL * chord.norm() * length
        });
        sweeps_area.then_some(moved)
    }

    /// The stored directrix spline with its knots mapped into `u`.
    fn remapped(&self) -> Option<NurbsCurve> {
        let directrix = self.spline?;
        // Equal intervals state no map. Arithmetic on them can move a knot.
        let carrier = match self.carrier {
            Carrier::Affine {
                surface,
                directrix,
                reversed,
            } if surface == directrix => Carrier::Identity {
                domain: Some(surface),
                reversed,
            },
            carrier => carrier,
        };
        let mut knots = directrix
            .knots()
            .as_slice()
            .iter()
            .map(|&t| carrier.backward(t))
            .collect::<Option<Vec<_>>>()?;
        let mut poles = directrix.pole_rows().clone();
        if carrier.reversed() {
            knots.reverse();
            poles.reverse();
        }
        // Affine rounding can step a knot below the one before it by an ulp.
        for at in 1..knots.len() {
            knots[at] = knots[at].max(knots[at - 1]);
        }
        if !knots_nondecreasing(&knots) {
            return None;
        }
        NurbsCurve::new(directrix.degree(), knots, poles, false).ok()
    }

    /// Whether `moved` meets the surface at `v = 0` within `tolerance` at the
    /// ends and the middle of `u_range`. `None` where a probe is refused.
    fn agrees(
        moved: &NurbsCurve,
        u_range: [f64; 2],
        tolerance: f64,
        evaluation: &FitEvaluation<'_>,
        budget: &mut FitBudget,
        evaluate: &mut Evaluate<'_>,
    ) -> Option<bool> {
        for fraction in [0.0, 0.5, 1.0] {
            let u = parameter(u_range, fraction);
            let Some(left) = budget.samples.checked_sub(1) else {
                budget.samples_ran_out = true;
                return None;
            };
            budget.samples = left;
            let exact = evaluate(u, 0.0)?;
            let point = keep_refusal(
                &evaluation.refusal,
                evaluation
                    .admission()
                    .within_work_slice(&evaluation.work, |admission| {
                        nurbs_curve_point_at(admission, moved, u)
                    }),
            )?;
            let residual = point.get().distance(exact);
            if residual.is_nan() || residual > tolerance {
                return Some(false);
            }
        }
        Some(true)
    }

    /// The directrix poles `poles` over `u_knots`, each moved to both ends of
    /// `v_range`, as a surface of degree one in `v`.
    fn extrude(
        &self,
        degree: u32,
        u_knots: Vec<f64>,
        poles: NurbsPoles3<FinitePoint3>,
        v_range: [f64; 2],
        budget: &mut FitBudget,
    ) -> Option<NurbsSurface> {
        let moved = |pole: FinitePoint3| {
            let pole = pole.get();
            v_range.map(|v| {
                Point3::new(
                    pole.x + v * self.direction.x,
                    pole.y + v * self.direction.y,
                    pole.z + v * self.direction.z,
                )
            })
        };
        let grid = match poles {
            NurbsPoles3::Polynomial { points } => NurbsPoleGrid::Polynomial {
                rows: points
                    .into_iter()
                    .map(|pole| moved(pole).to_vec())
                    .collect(),
            },
            NurbsPoles3::Rational { points } => NurbsPoleGrid::Rational {
                rows: points
                    .into_iter()
                    .map(|WeightedPole3 { point, weight }| {
                        moved(point)
                            .map(|point| WeightedPole3 { point, weight })
                            .to_vec()
                    })
                    .collect(),
            },
        };
        let count = grid_count(&grid)?;
        budget.largest_grid = budget.largest_grid.max(count);
        let left = budget.poles.checked_sub(count)?;
        let surface = NurbsSurface::new(
            NurbsSurfaceAxis::new(degree, u_knots, false),
            NurbsSurfaceAxis::new(
                1,
                vec![v_range[0], v_range[0], v_range[1], v_range[1]],
                false,
            ),
            grid,
            false,
        )
        .ok()?;
        budget.poles = left;
        Some(surface)
    }
}

fn grid_count(grid: &NurbsPoleGrid) -> Option<usize> {
    match grid {
        NurbsPoleGrid::Polynomial { rows } => rows.len().checked_mul(2),
        NurbsPoleGrid::Rational { rows } => rows.len().checked_mul(2),
    }
}

#[cfg(test)]
mod tests;
