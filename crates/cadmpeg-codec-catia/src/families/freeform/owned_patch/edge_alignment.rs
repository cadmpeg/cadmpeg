// SPDX-License-Identifier: Apache-2.0
//! Parameter alignment for two occurrences of the same native edge.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::periods::lifted;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::minimum::{narrowed, Minimum};
use cadmpeg_ir::scalar::FinitePoint3;

use super::super::{parameter_cache::memoize, rolling_ball_patch::fit_edge_with_error};
use super::{curve_point, interval_parameter, Use, GAP_MM};

const POLE_COSINE_TOLERANCE: f64 = 1.0e-7;
const ENDPOINT_ROUNDOFF_MM: f64 = 1.0e-6;
const LOCUS_STEPS: u32 = 64;
const PROJECTION_STEPS: u32 = 48;
const UV_FIT_TOLERANCE: f64 = 1.0e-6;
const UV_FIT_FALLBACK: f64 = 1.0e-4;
const UV_FIT_PACING_FALLBACK: f64 = 1.0e-3;
const UV_FITS: [f64; 3] = [UV_FIT_TOLERANCE, UV_FIT_FALLBACK, UV_FIT_PACING_FALLBACK];
// resource-cap: MAX_ENDPOINT_SEED_GAP_MM = N
const MAX_ENDPOINT_SEED_GAP_MM: f64 = 0.005;

pub(super) fn edge_relation(first: &Use, second: &Use) -> Option<bool> {
    let same =
        first.vertices[0].0 == second.vertices[0].0 && first.vertices[1].0 == second.vertices[1].0;
    let reversed =
        first.vertices[0].0 == second.vertices[1].0 && first.vertices[1].0 == second.vertices[0].0;
    (same != reversed && (first.forward != second.forward) == same).then_some(same)
}

fn evaluate_uv(pcurve: &PcurveGeometry, t: f64) -> Option<Point2> {
    eval::decode::pcurve_uv(EvaluationAdmission::Standard, pcurve, t)
        .ok()
        .map(cadmpeg_ir::scalar::FinitePoint2::get)
}

fn solved_lift(surface: &SolvedSurfaceGeometry, uv: Point2) -> Option<Point3> {
    eval::decode::surface_point(EvaluationAdmission::Standard, surface, uv.u, uv.v)
        .ok()
        .map(FinitePoint3::get)
}

fn fit_on_surface(
    curve: &NurbsCurve,
    uv_at: impl Fn(f64) -> Option<[f64; 3]>,
    tolerances: &[f64],
    max_lift: f64,
    lift: impl Fn(Point2) -> Option<Point3>,
) -> Option<(PcurveGeometry, f64)> {
    let range = curve.full_knot_endpoints();
    tolerances.iter().find_map(|tolerance| {
        let fit = fit_edge_with_error(range, &uv_at, *tolerance)?;
        let nurbs = PcurveNurbs::project(&fit, |pole| Point2::new(pole.x, pole.y)).ok()?;
        let pcurve = PcurveGeometry::Nurbs { nurbs };
        let error = lift_error(curve, &pcurve, max_lift, &lift)?;
        Some((pcurve, error))
    })
}

fn lift_error(
    curve: &NurbsCurve,
    pcurve: &PcurveGeometry,
    max_lift: f64,
    lift: impl Fn(Point2) -> Option<Point3>,
) -> Option<f64> {
    let range = curve.full_knot_endpoints();
    let mut error = 0.0_f64;
    for step in 0..=LOCUS_STEPS {
        let parameter = interval_parameter(range, f64::from(step) / f64::from(LOCUS_STEPS));
        let lifted = lift(evaluate_uv(pcurve, parameter)?)?;
        let gap = lifted.distance(curve_point(curve, parameter)?);
        if gap > max_lift {
            return None;
        }
        error = error.max(gap);
    }
    Some(error)
}

pub(super) fn align(first: &Use, second: &mut Use, surface: &SolvedSurfaceGeometry) -> Option<()> {
    align_with_tolerance(first, second, surface, GAP_MM)
}

pub(super) fn align_seed(
    first: &Use,
    second: &mut Use,
    surface: &SolvedSurfaceGeometry,
) -> Option<()> {
    align_with_tolerance(first, second, surface, MAX_ENDPOINT_SEED_GAP_MM)
}

fn align_with_tolerance(
    first: &Use,
    second: &mut Use,
    surface: &SolvedSurfaceGeometry,
    max_endpoint_gap: f64,
) -> Option<()> {
    let same = edge_relation(first, second)?;
    let [lo, hi] = first.curve.full_knot_endpoints();
    let [s0, s1] = second.curve.full_knot_endpoints();
    let [start, end] = if same { [s0, s1] } else { [s1, s0] };
    let second_at = |fraction: f64| interval_parameter([start, end], fraction);
    let eval_second = memoize(|fraction| curve_point(&second.curve, second_at(fraction)));
    let samples = (0..=LOCUS_STEPS)
        .map(|i| eval_second(f64::from(i) / f64::from(LOCUS_STEPS)))
        .collect::<Option<Vec<_>>>()?;
    let calculate_project = |parameter: f64| {
        let point = curve_point(&first.curve, parameter)?;
        if parameter == lo {
            if point.distance(*samples.first()?) <= GAP_MM {
                return Some(0.0);
            }
            if point.distance(*samples.first()?) > max_endpoint_gap {
                return None;
            }
        }
        if parameter == hi {
            if point.distance(*samples.last()?) <= GAP_MM {
                return Some(1.0);
            }
            if point.distance(*samples.last()?) > max_endpoint_gap {
                return None;
            }
        }
        let mut ranked = Vec::new();
        for (i, pair) in samples.windows(2).enumerate() {
            let distance = point.segment_distance_if_nondegenerate(pair[0], pair[1])?;
            ranked.push((i, distance));
        }
        let &(index, _) = ranked.iter().min_by(|(_, a), (_, b)| a.total_cmp(b))?;
        if ranked.iter().any(|&(i, distance)| {
            i.abs_diff(index) > 2
                && distance <= GAP_MM
                && i.checked_sub(1)
                    .and_then(|j| ranked.get(j))
                    .is_none_or(|&(_, d)| distance < d)
                && i.checked_add(1)
                    .and_then(|j| ranked.get(j))
                    .is_none_or(|&(_, d)| distance <= d)
        }) {
            return None;
        }
        let denominator = f64::from(LOCUS_STEPS);
        let first = *samples.get(index)?;
        let index = f64::from(u32::try_from(index).ok()?);
        let a = (index - 1.0).max(0.0) / denominator;
        let b = (index + 2.0).min(denominator) / denominator;
        let from = Minimum {
            parameter: index / denominator,
            value: point.distance(first),
        };
        let gap = |fraction| eval_second(fraction).map(|at| point.distance(at)).ok_or(());
        let nearest = narrowed([a, b], from, PROJECTION_STEPS, f64::NEG_INFINITY, gap).ok()?;
        (nearest.value <= GAP_MM).then_some(nearest.parameter)
    };
    let project = memoize(calculate_project);
    let parameter_at =
        |step: u32| interval_parameter([lo, hi], f64::from(step) / f64::from(LOCUS_STEPS));
    let mut previous = 0.0;
    for i in 1..LOCUS_STEPS {
        let fraction = project(parameter_at(i))?;
        if fraction <= previous || fraction >= 1.0 {
            return None;
        }
        previous = fraction;
    }
    let evaluate = |t| {
        let uv = evaluate_uv(&second.pcurve, second_at(project(t)?))?;
        Some([uv.u, uv.v, 0.0])
    };
    let (pcurve, _) = fit_on_surface(&first.curve, evaluate, &UV_FITS, GAP_MM, |uv| {
        solved_lift(surface, uv)
    })?;
    drop(project);
    drop(eval_second);
    second.curve = first.curve.clone();
    second.vertices = first.vertices;
    second.forward = second.forward == same;
    second.pcurve = pcurve;
    Some(())
}

pub(super) fn shared_center(
    first: &Use,
    second: &Use,
    first_surface: &SolvedSurfaceGeometry,
    second_surface: &SolvedSurfaceGeometry,
) -> Option<(Use, Use)> {
    let same = edge_relation(first, second)?;
    let range = first.curve.full_knot_endpoints();
    let other = second.curve.full_knot_endpoints();
    let eval = |t| {
        let fraction = cadmpeg_ir::scalar::parameter_fraction(t, range[0], range[1])?.get();
        let p = curve_point(&first.curve, t)?;
        let q = curve_point(
            &second.curve,
            interval_parameter(other, if same { fraction } else { 1.0 - fraction }),
        )?;
        Some([p.x.midpoint(q.x), p.y.midpoint(q.y), p.z.midpoint(q.z)])
    };
    let mut center = first.clone();
    center.curve = fit_edge_with_error(range, eval, GAP_MM / 16.0)?;
    for ((_, pt), t) in center.vertices.iter_mut().zip(range) {
        *pt = curve_point(&center.curve, t)?;
    }
    let right = reproject_with_order(&center, second, second_surface, GAP_MM, same)?;
    let left = reproject_with_order(&center, first, first_surface, GAP_MM, true)?;
    Some((left, right))
}

pub(super) fn reproject(
    edge: &Use,
    occurrence: &Use,
    surface: &SolvedSurfaceGeometry,
) -> Option<Use> {
    reproject_with_tolerance(edge, occurrence, surface, GAP_MM)
}

pub(super) fn reproject_corroborated(
    edge: &Use,
    occurrence: &Use,
    surface: &SolvedSurfaceGeometry,
) -> Option<Use> {
    let max_lift = match surface {
        SolvedSurfaceGeometry::Plane(_) => occurrence
            .inferred_accuracy
            .map_or(GAP_MM, |accuracy| accuracy.bound_mm + GAP_MM),
        _ => GAP_MM,
    };
    if max_lift <= GAP_MM {
        return reproject(edge, occurrence, surface);
    }
    reproject_with_tolerance(edge, occurrence, surface, max_lift)
}

fn reproject_with_tolerance(
    edge: &Use,
    occurrence: &Use,
    surface: &SolvedSurfaceGeometry,
    max_lift: f64,
) -> Option<Use> {
    let same = edge_relation(edge, occurrence)?;
    reproject_with_order(edge, occurrence, surface, max_lift, same)
}

fn reproject_with_order(
    edge: &Use,
    occurrence: &Use,
    surface: &SolvedSurfaceGeometry,
    max_lift: f64,
    same: bool,
) -> Option<Use> {
    let [lo, hi] = occurrence.curve.full_knot_endpoints();
    let occurrence_range = if same { [lo, hi] } else { [hi, lo] };
    let seed_fn = |fraction| {
        evaluate_uv(
            &occurrence.pcurve,
            interval_parameter(occurrence_range, fraction),
        )
    };
    let (pcurve, lift_error_mm) = match surface {
        SolvedSurfaceGeometry::Nurbs(spline) => project_bounded(edge, spline, seed_fn, max_lift)?,
        analytic => {
            let range = edge.curve.full_knot_endpoints();
            let project = |parameter| {
                let fraction =
                    cadmpeg_ir::scalar::parameter_fraction(parameter, range[0], range[1])?.get();
                let seed = seed_fn(fraction);
                let point = curve_point(&edge.curve, parameter)?;
                let mut uv = eval::analytic_surface_parameters_solved(analytic, point)?.get();
                if let Some(seed) = seed {
                    uv = lifted(uv, seed, analytic.parameter_periods());
                    // Longitude at a pole comes from the incident meridian.
                    if matches!(analytic, SolvedSurfaceGeometry::Sphere(_))
                        && uv.v.cos().abs() < POLE_COSINE_TOLERANCE
                    {
                        uv.u = seed.u;
                    }
                }
                let lifted = solved_lift(surface, uv)?;
                (point.distance(lifted) <= max_lift).then_some([uv.u, uv.v, 0.0])
            };
            fit_on_surface(
                &edge.curve,
                project,
                &[UV_FIT_TOLERANCE, UV_FIT_FALLBACK],
                max_lift,
                |uv| solved_lift(surface, uv),
            )?
        }
    };
    Some(Use {
        pcurve,
        forward: occurrence.forward == same,
        inferred_accuracy: occurrence.inferred_accuracy,
        lift_error_mm,
        ..edge.clone()
    })
}

pub(super) fn project_spline(
    edge: &Use,
    spline: &NurbsSurface,
    seed: impl Fn(f64) -> Option<Point2>,
) -> Option<(PcurveGeometry, f64)> {
    project_bounded(edge, spline, seed, GAP_MM)
}

fn project_bounded(
    edge: &Use,
    spline: &NurbsSurface,
    seed: impl Fn(f64) -> Option<Point2>,
    tolerance: f64,
) -> Option<(PcurveGeometry, f64)> {
    let range = edge.curve.full_knot_endpoints();
    let lift = |uv: Point2| {
        eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, spline, uv.u, uv.v)
            .ok()
            .map(FinitePoint3::get)
    };
    let project = |parameter| {
        let fraction = cadmpeg_ir::scalar::parameter_fraction(parameter, range[0], range[1])?.get();
        let seed = seed(fraction)?;
        let point = curve_point(&edge.curve, parameter)?;

        let uv = eval::nurbs_surface_parameter_and_point_near_point(
            EvaluationAdmission::Standard,
            spline,
            point,
            Some(seed),
        )
        .map(|found| found.map(|(uv, _)| uv))
        .ok()??
        .get();
        let lifted = lift(uv)?;
        (point.distance(lifted) <= tolerance).then_some([uv.u, uv.v, 0.0])
    };
    let project = memoize(project);
    fit_on_surface(&edge.curve, project, &UV_FITS, tolerance, lift).or_else(|| {
        let direct = |t| {
            let fraction = cadmpeg_ir::scalar::parameter_fraction(t, range[0], range[1])?.get();
            let point = seed(fraction)?;
            (lift(point)?.distance(curve_point(&edge.curve, t)?) <= tolerance)
                .then_some([point.u, point.v, 0.0])
        };
        fit_on_surface(&edge.curve, direct, &UV_FITS, tolerance, lift)
    })
}

/// Only clamped curves interpolate their first and last poles.
pub(super) fn at_vertices(edge: &Use, ends: [Point3; 2]) -> Option<(NurbsCurve, f64)> {
    if edge.vertices[0].0 == edge.vertices[1].0 {
        return None;
    }
    let (fitted, gap) = pin_ends(&edge.curve, ends)?;
    (gap > ENDPOINT_ROUNDOFF_MM && gap <= cadmpeg_ir::units::COINCIDENCE_TOLERANCE)
        .then_some((fitted, gap))
}

pub(super) fn pin_ends(curve: &NurbsCurve, ends: [Point3; 2]) -> Option<(NurbsCurve, f64)> {
    let range = curve.full_knot_endpoints();
    if cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
        curve.degree(),
        curve.knots(),
        curve.pole_count(),
    )? != range
    {
        return None;
    }
    let mut gap = 0.0_f64;
    let last = curve.pole_count().checked_sub(1)?;
    let mut indices = 0..;
    let fitted = curve.map_control_points(|point| {
        let target = match indices.next() {
            Some(0) => ends[0],
            Some(n) if n == last => ends[1],
            _ => return point,
        };
        gap = gap.max(point.distance(target));
        target
    })?;
    Some((fitted, gap))
}

/// Near a collapsed end, an independently fitted edge can project onto
/// the opposite rail. Keep the exact isocurve in the shared edge domain.
pub(super) fn tip_rail(
    edge: &Use,
    surface: &SolvedSurfaceGeometry,
    range: [f64; 2],
    same: bool,
) -> Option<NurbsCurve> {
    let SolvedSurfaceGeometry::Nurbs(spline) = surface else {
        return None;
    };
    let [a, b] = edge.curve.full_knot_endpoints();
    let uv = |t| evaluate_uv(&edge.pcurve, t).map(|p| [p.u, p.v]);
    let mut ends = [uv(a)?, uv(b)?];
    // Only the boundary itself is a rail. Nearby interior trims must
    // retain their own fitted curve and endpoint offsets.
    let v = ends[0][1];
    let knots = spline.v_knots();
    if v != ends[1][1] || (v != *knots.first()? && v != *knots.last()?) {
        return None;
    }
    let collapsed = |i| {
        let Some(p) = spline.pole(i, 0) else {
            return false;
        };
        (1..spline.v_count()).all(|j| {
            spline
                .pole(i, j)
                .is_some_and(|q| p.get().distance(q.get()) <= GAP_MM)
        })
    };
    if !collapsed(0) && !collapsed(spline.u_count().checked_sub(1)?) {
        return None;
    }
    if !same {
        ends.reverse();
    }
    crate::nurbs::exact_isocurve(spline, ends, range)
}

pub(super) fn rail_matches(
    curve: &NurbsCurve,
    edge: &Use,
    surface: &SolvedSurfaceGeometry,
    same: bool,
) -> bool {
    let range = curve.full_knot_endpoints();
    let local = edge.curve.full_knot_endpoints();
    (0..=LOCUS_STEPS).all(|step| {
        let f = f64::from(step) / f64::from(LOCUS_STEPS);
        let t = interval_parameter(local, if same { f } else { 1. - f });
        let Some(point) = curve_point(curve, interval_parameter(range, f)) else {
            return false;
        };
        curve_point(&edge.curve, t).is_some_and(|p| p.distance(point) <= GAP_MM)
            && evaluate_uv(&edge.pcurve, t)
                .and_then(|uv| solved_lift(surface, uv))
                .is_some_and(|p| p.distance(point) <= GAP_MM)
    })
}

pub(super) fn fits_surface(edge: &Use, surface: &SolvedSurfaceGeometry) -> bool {
    lift_error(&edge.curve, &edge.pcurve, GAP_MM, |uv| {
        solved_lift(surface, uv)
    })
    .is_some()
}

pub(super) fn on_recovered_curve(
    edge: &Use,
    occurrence: &Use,
    surface: &SolvedSurfaceGeometry,
) -> Option<Use> {
    let same = occurrence.vertices[0].0 == edge.vertices[0].0;
    if same && edge.curve.full_knot_endpoints() == occurrence.curve.full_knot_endpoints() {
        if let Some(lift_error_mm) = lift_error(&edge.curve, &occurrence.pcurve, GAP_MM, |uv| {
            solved_lift(surface, uv)
        }) {
            return Some(Use {
                curve: edge.curve.clone(),
                lift_error_mm,
                ..occurrence.clone()
            });
        }
    }
    reproject_with_order(edge, occurrence, surface, GAP_MM, same)
}

pub(super) fn lifted_endpoint(
    side: &Use,
    surface: &SolvedSurfaceGeometry,
    t: f64,
) -> Option<Point3> {
    solved_lift(surface, evaluate_uv(&side.pcurve, t)?)
}

/// Restrict a space curve only at a station supplied by the incident chart.
/// The fitted 2D image may depart from that curve by the recorded map
/// accuracy. Neither the vertex nor the station search uses this allowance.
pub(super) fn recover_mapped(
    edge: &Use,
    occ: &Use,
    surface: &SolvedSurfaceGeometry,
    other: &SolvedSurfaceGeometry,
) -> Option<(Use, Option<Use>)> {
    let accuracy = occ.inferred_accuracy?;
    let limit = accuracy.bound_mm + GAP_MM;
    if let Some(result) = reproject_with_tolerance(edge, occ, surface, limit) {
        return Some((result, None));
    }
    let same = edge_relation(edge, occ)?;
    let mut cut = edge.curve.full_knot_endpoints();
    let bounds = cut;
    for (i, pt) in accuracy.stations.into_iter().enumerate() {
        let Some(pt) = pt else {
            continue;
        };
        let k = if same { i } else { 1usize.checked_sub(i)? };
        let endpoint = curve_point(&edge.curve, cut[k])?;
        if endpoint.distance(pt) <= GAP_MM || endpoint.distance(pt) > limit {
            continue;
        }
        let seed = Minimum {
            parameter: cut[k],
            value: endpoint.distance(pt),
        };
        let gap = |t| {
            curve_point(&edge.curve, t)
                .map(|p| p.distance(pt))
                .ok_or(())
        };
        let best = narrowed(bounds, seed, PROJECTION_STEPS, f64::NEG_INFINITY, gap).ok()?;
        if best.value <= GAP_MM {
            cut[k] = best.parameter;
        }
    }
    if cut == bounds || cut[0] >= cut[1] {
        return None;
    }
    let mut restricted = edge.clone();
    restricted.curve = edge.curve.restricted(cut, 0.).ok()?;
    // A previously trimmed spline still declares the old interval on its
    // wrapper. Restrict the basis itself so that both curves end together.
    let basis = match &edge.pcurve {
        PcurveGeometry::Trimmed(trim)
            if trim.same_sense() && trim.parameter_range().endpoints() == bounds =>
        {
            trim.basis()
        }
        geometry => geometry,
    };
    if let PcurveGeometry::Nurbs { nurbs } = basis {
        restricted.pcurve = PcurveGeometry::Nurbs {
            nurbs: nurbs.restricted(cut, 0.).ok()?,
        };
    }
    if !fits_surface(&restricted, other) {
        return None;
    }
    let result = reproject_with_tolerance(&restricted, occ, surface, limit)?;
    Some((result, Some(restricted)))
}

#[cfg(test)]
mod tests {
    use super::*;

    mod recovery;
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::math::Vector3;

    fn edge(points: Vec<Point2>, forward: bool) -> Use {
        let degree = u32::try_from(points.len() - 1).expect("valid test edge or pcurve");
        let knots = [0.0, 1.0]
            .into_iter()
            .flat_map(|t| std::iter::repeat_n(t, points.len()))
            .collect::<Vec<_>>();
        let lift = |p: &Point2| Point3::new(p.u, p.v, 0.0);
        let curve = NurbsCurve::from_lanes(
            degree,
            knots.clone(),
            points.iter().map(lift).collect(),
            None,
            false,
        )
        .expect("valid test edge or pcurve");
        let vertices = [
            (1, lift(&points[0])),
            (2, lift(points.last().expect("valid test edge or pcurve"))),
        ];
        let nurbs = PcurveNurbs::from_lanes(degree, knots, points, None, false)
            .expect("valid test edge or pcurve");
        Use {
            edge: 0,
            vertices,
            curve,
            pcurve: PcurveGeometry::Nurbs { nurbs },
            forward,
            inferred_accuracy: None,
            lift_error_mm: 0.0,
        }
    }

    #[test]
    fn collapsed_rail_preserves_shared_edge_order_and_range() {
        use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurfaceAxis};
        let patch = |width| {
            let axis = || NurbsSurfaceAxis::new(1, vec![0., 0., 1., 1.], false);
            let rows = vec![
                vec![Point3::new(0., 0., 0.), Point3::new(0., 1., 0.)],
                vec![Point3::new(1., 0., 0.), Point3::new(1., width, 0.)],
            ];
            let grid = NurbsPoleGrid::from_lanes(rows, None).expect("grid");
            SolvedSurfaceGeometry::Nurbs(
                NurbsSurface::new(axis(), axis(), grid, false).expect("patch"),
            )
        };
        let side = edge(vec![Point2::new(0.25, 1.), Point2::new(1., 1.)], true);
        let range = [2., 5.];
        let rail = tip_rail(&side, &patch(0.), range, false).expect("reversed rail");
        assert_eq!(rail.full_knot_endpoints(), range);
        assert_eq!(curve_point(&rail, 2.), Some(Point3::new(1., 0., 0.)));
        assert_eq!(curve_point(&rail, 5.), Some(Point3::new(0.25, 0.75, 0.)));
        let mut occurrence = side.clone();
        occurrence.curve = tip_rail(&side, &patch(0.), [0., 1.], true).expect("local rail");
        assert!(rail_matches(&rail, &occurrence, &patch(0.), false));
        assert!(!rail_matches(&rail, &occurrence, &patch(0.), true));
        assert!(!rail_matches(&rail, &occurrence, &patch(0.01), false));
        assert!(tip_rail(&side, &patch(1.), range, true).is_none());
        let inset = 1.0_f64.next_down();
        let interior = edge(vec![Point2::new(0., inset), Point2::new(1., inset)], true);
        assert!(tip_rail(&interior, &patch(0.), range, true).is_none());
        let diagonal = edge(vec![Point2::new(0., 0.), Point2::new(1., 1.)], true);
        assert!(tip_rail(&diagonal, &patch(0.), range, true).is_none());
    }

    #[test]
    fn mapped_projection_requires_a_native_bound_and_a_compatible_traversal() {
        let plane = |z| {
            SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0., 0., z),
                    Vector3::new(0., 0., 1.),
                    Vector3::new(1., 0., 0.),
                )
                .expect("plane"),
            )
        };
        let first = edge(vec![Point2::new(0., 0.), Point2::new(1., 0.)], true);
        let mut second = first.clone();
        second.forward = false;
        let project = |side: &Use| recover_mapped(&first, side, &plane(0.004), &plane(0.0));
        assert!(project(&second).is_none());
        let accuracy = |bound_mm| {
            Some(super::super::InferredEdgeAccuracy {
                source: 1,
                bound_mm,
                stations: [None; 2],
            })
        };
        second.inferred_accuracy = accuracy(0.002);
        assert!(project(&second).is_none());
        second.inferred_accuracy = accuracy(0.004);
        let (mapped, peer) = project(&second).expect("corroborated bound");
        assert!(peer.is_none());
        assert_eq!(mapped.vertices, first.vertices);
        assert!((mapped.lift_error_mm - 0.004).abs() < 1e-10);
        second.forward = true;
        assert!(project(&second).is_none());
    }

    #[test]
    fn shortening_a_mapped_edge_requires_a_station_on_the_curve() {
        use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurfaceAxis};
        let axis = || NurbsSurfaceAxis::new(1, vec![0., 0., 1., 1.], false);
        let rows = [0.02, 1.].map(|x| [0., 1.].map(|y| Point3::new(x, y, 0.)).to_vec());
        let grid = NurbsPoleGrid::from_lanes(rows.to_vec(), None).expect("grid");
        let patch = SolvedSurfaceGeometry::Nurbs(
            NurbsSurface::new(axis(), axis(), grid, false).expect("patch"),
        );
        let peer = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0., 0., 0.),
                Vector3::new(0., 0., 1.),
                Vector3::new(1., 0., 0.),
            )
            .expect("plane"),
        );
        let first = edge(vec![Point2::new(0., 0.), Point2::new(1., 0.)], true);
        let recover = |prior: &Use, y| {
            let mut second = first.clone();
            second.forward = false;
            second.inferred_accuracy = Some(super::super::InferredEdgeAccuracy {
                source: 1,
                bound_mm: 0.011,
                stations: [Some(Point3::new(0.01, y, 0.)), None],
            });
            recover_mapped(prior, &second, &patch, &peer)
        };
        assert!(recover(&first, 0.002).is_none());
        let (mapped, restricted) = recover(&first, 0.).expect("station on edge");
        let restricted = restricted.expect("trimmed peer");
        let range = restricted.curve.full_knot_endpoints();
        assert!((range[0] - 0.01).abs() <= GAP_MM);
        assert_eq!(mapped.curve.full_knot_endpoints(), range);
        assert_eq!(restricted.vertices, first.vertices);
        assert!(fits_surface(&restricted, &peer));

        let mut wrapped = first.clone();
        wrapped.pcurve = PcurveGeometry::Trimmed(
            cadmpeg_ir::geometry::pcurve::TrimmedPcurve::try_new(
                [0., 1.],
                true,
                Box::new(first.pcurve.clone()),
            )
            .expect("previously trimmed spline"),
        );
        let (_, other) = recover(&wrapped, 0.).expect("same station on trimmed basis");
        assert_eq!(other.expect("trimmed peer").pcurve, restricted.pcurve);
    }

    #[test]
    fn a_projected_edge_states_its_distance_from_the_spline() {
        use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurfaceAxis};
        let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let above = 0.0005;
        let row = |x| [0.0, 1.0].map(|y| Point3::new(x, y - 0.5, above)).to_vec();
        let rows = vec![row(0.0), row(1.0)];
        let grid = NurbsPoleGrid::from_lanes(rows, None).expect("grid");
        let spline = NurbsSurface::new(axis(), axis(), grid, false).expect("surface");
        let side = edge(vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)], true);
        let (_, error) =
            project_spline(&side, &spline, |t| Some(Point2::new(t, 0.5))).expect("projected edge");
        assert!((error - above).abs() < 1.0e-9, "{error}");
    }

    #[test]
    fn shared_curve_must_lift_on_both_incident_planes() {
        let plane = |z| {
            SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, z),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("plane"),
            )
        };
        let first = edge(vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)], true);
        let raised = |z| {
            let mut side = first.clone();
            side.forward = false;
            side.curve = NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(0.0, 0.0, z), Point3::new(1.0, 0.0, z)],
                None,
                false,
            )
            .expect("line");
            for (_, p) in &mut side.vertices {
                p.z = z;
            }
            side
        };
        let second = raised(0.0015);
        assert!(reproject(&first, &second, &plane(0.0015)).is_none());
        let (a, b) =
            shared_center(&first, &second, &plane(0.0), &plane(0.0015)).expect("shared line");
        assert_ne!(a.forward, b.forward);
        assert_eq!(a.curve, b.curve);
        assert!((curve_point(&a.curve, 0.5).expect("midpoint").z - 0.00075).abs() < 1e-12);
        assert!(shared_center(&first, &raised(0.0021), &plane(0.0), &plane(0.0021)).is_none());
    }

    #[test]
    fn shared_edge_alignment_accepts_different_pacing_and_refuses_different_loci() {
        let plane = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid test edge or pcurve"),
        );
        let first = edge(vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)], true);
        let mut same = edge(
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(0.25, 0.0),
                Point2::new(1.0, 0.0),
            ],
            false,
        );
        assert!(
            (evaluate_uv(&same.pcurve, 0.5)
                .expect("valid test edge or pcurve")
                .u
                - 0.5)
                .abs()
                > GAP_MM
        );
        align(&first, &mut same, &plane).expect("valid test edge or pcurve");
        assert!(
            (evaluate_uv(&same.pcurve, 0.5)
                .expect("valid test edge or pcurve")
                .u
                - 0.5)
                .abs()
                <= UV_FIT_TOLERANCE
        );
        assert!(!same.forward);
        let mut different = edge(
            vec![
                Point2::new(0.0, 0.0),
                Point2::new(0.25, 0.1),
                Point2::new(1.0, 0.0),
            ],
            false,
        );
        assert!(align(&first, &mut different, &plane).is_none());
    }
}
