// SPDX-License-Identifier: Apache-2.0
//! What a search for the parameter interval of a coedge's pcurve starts from:
//! the parameters to seed a search at, and the parameter domains of curves and
//! surfaces.

use std::collections::HashSet;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimit};

use crate::eval::admission::EvaluationAdmission;
use crate::geometry::nurbs::nurbs_pcurve_parameter_domain;
use crate::geometry::pcurve::{Pcurve, PcurveGeometry};
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use crate::ids::{CurveId, SurfaceId};
use crate::index::{ModelIndex, StandardIndex};
use crate::math::Point3;
use crate::scalar::{
    interpolate, DirectedParameterRange, FiniteReal, FiniteVector, IncreasingParameterInterval,
};
use crate::topology::PcurveUse;

/// Equal divisions of a pcurve's domain whose division points seed a search.
const GRID_DIVISIONS: u32 = 64;

/// The most spans of a pcurve whose own parameters seed a search.
// resource-cap: MAX_BREAK_SEEDS = N
const MAX_BREAK_SEEDS: usize = 128;

/// The parameters at which a search for a point of the surface `surface_id`
/// along `pcurve` starts, distinct and finite, in the order to try them.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when the pcurve nests past the session's depth.
pub fn search_seeds(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    surface: &SurfaceGeometry,
    pcurve: &PcurveGeometry,
) -> Result<Vec<f64>, ResourceLimit> {
    let mut seeds = vec![0.0];
    if let Some(domain) = pcurve
        .parameter_domain(ctx)?
        .map(IncreasingParameterInterval::endpoints)
    {
        push_domain_seeds(pcurve, domain, &mut seeds);
    }
    // A stale trim does not bound the search.
    let whole = untrimmed(pcurve);
    if let Some(domain) = untrimmed_domain(ctx, pcurve)? {
        push_domain_seeds(whole, domain, &mut seeds);
    }
    if pcurve.has_angular_parameterization() {
        seeds.extend([
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
            std::f64::consts::PI * 1.5,
        ]);
    }
    if let Some((origin, direction)) = pcurve.line_parameters(ctx)? {
        let lines = [(origin.u, direction.u), (origin.v, direction.v)];
        let periodic = surface
            .solved()
            .map_or([None, None], SolvedSurfaceGeometry::periodic_domains);
        for (domain, (origin, direction)) in periodic.into_iter().zip(lines) {
            let Some(domain) = domain.filter(|_| direction != 0.0) else {
                continue;
            };
            seeds.extend(
                [0.0, 0.25, 0.5, 0.75, 1.0]
                    .into_iter()
                    .filter_map(|fraction| periodic_coordinate(domain, fraction))
                    .map(|coordinate| (coordinate - origin) / direction),
            );
        }
        let domains = surface_parameter_domains(ctx, index, surface_id, surface)?;
        for (domain, (origin, direction)) in domains.into_iter().zip(lines) {
            let Some([lower, upper]) = domain.filter(|_| direction != 0.0) else {
                continue;
            };
            seeds.extend(
                [lower, lower.midpoint(upper), upper]
                    .into_iter()
                    .map(|boundary| (boundary - origin) / direction),
            );
        }
    }
    retain_distinct_finite(&mut seeds);
    Ok(seeds)
}

/// The ends and middle of the domain, a grid inside it, and the breaks of the
/// pcurve with the middle of each span between them.
fn push_domain_seeds(pcurve: &PcurveGeometry, [start, end]: [f64; 2], seeds: &mut Vec<f64>) {
    let at_fraction = |fraction: f64| {
        let ordinary = start + (end - start) * fraction;
        if ordinary.is_finite() {
            Some(ordinary)
        } else {
            interpolate(start, end, fraction).map(FiniteReal::get)
        }
    };
    seeds.push(start);
    seeds.extend(at_fraction(0.5));
    seeds.push(end);
    seeds.extend(
        (1..GRID_DIVISIONS)
            .filter(|step| *step != GRID_DIVISIONS / 2)
            .map(|step| f64::from(step) / f64::from(GRID_DIVISIONS))
            .filter_map(at_fraction),
    );
    let mut fractions = vec![0.0, 1.0];
    fractions.extend(break_fractions(pcurve, [start, end]));
    fractions.sort_unstable_by(f64::total_cmp);
    fractions.dedup_by(|left, right| *left == *right);
    seeds.extend(
        spread(&fractions)
            .filter(|fraction| *fraction != 0.0 && *fraction != 0.5 && *fraction != 1.0)
            .filter_map(at_fraction),
    );
    let middles = fractions
        .windows(2)
        .map(|window| window[0] + (window[1] - window[0]) * 0.5)
        .collect::<Vec<_>>();
    seeds.extend(spread(&middles).filter_map(at_fraction));
}

/// At most [`MAX_BREAK_SEEDS`] of the values, the first and the last among
/// them and the others evenly between.
fn spread(values: &[f64]) -> impl Iterator<Item = f64> + '_ {
    let step = values.len().div_ceil(MAX_BREAK_SEEDS).max(1);
    let last = values.last().filter(|_| {
        values
            .len()
            .checked_sub(1)
            .is_some_and(|end| end % step != 0)
    });
    values.iter().step_by(step).chain(last).copied()
}

/// The fractions of the way from `parameters[0]` to `parameters[1]`, strictly
/// between the two, at which `pcurve` may turn: the knots of its spline and
/// the ends of each trim around it.
#[must_use]
pub fn break_fractions(pcurve: &PcurveGeometry, parameters: [f64; 2]) -> Vec<f64> {
    let mut breaks = pcurve.breaks().to_vec();
    let mut current = pcurve;
    loop {
        current = match current {
            PcurveGeometry::Trimmed(trimmed) => {
                breaks.extend(trimmed.parameter_range().endpoints());
                trimmed.basis()
            }
            PcurveGeometry::Offset(offset) => offset.basis(),
            PcurveGeometry::Transformed(placed) => placed.basis(),
            _ => break,
        };
    }
    breaks
        .into_iter()
        .filter_map(|parameter| {
            crate::scalar::parameter_fraction(parameter, parameters[0], parameters[1])
        })
        .map(FiniteReal::get)
        .filter(|fraction| *fraction > 0.0 && *fraction < 1.0)
        .collect()
}

fn retain_distinct_finite(seeds: &mut Vec<f64>) {
    let mut seen = HashSet::new();
    seeds.retain(|seed| seed.is_finite() && seen.insert((seed + 0.0).to_bits()));
}

fn periodic_coordinate([lower, upper]: [f64; 2], fraction: f64) -> Option<f64> {
    let period = upper - lower;
    if period.is_finite() {
        Some(lower + period * fraction)
    } else {
        interpolate(lower, upper, fraction).map(FiniteReal::get)
    }
}

/// The bounded parameter domain of each direction of a surface, of the
/// construction that defines it where one does.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when the session refuses the walk.
pub fn surface_parameter_domains(
    ctx: &DecodeContext<'_>,
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    surface: &SurfaceGeometry,
) -> Result<[Option<[f64; 2]>; 2], ResourceLimit> {
    let _depth = ctx.enter_nested_limit("surface parameter domain nesting")?;
    let definition = index
        .procedural_surface_for_surface(surface_id.as_str(), StandardIndex)
        .map(crate::geometry::ProceduralSurface::definition);
    Ok(match definition {
        Some(ProceduralSurfaceDefinition::Subset(payload)) => payload
            .parameter_ranges()
            .map(crate::scalar::DirectedParameterRange::endpoints)
            .map(|[first, last]| {
                let span = (last - first).abs();
                (span.is_finite() && span > 0.0).then_some([0.0, span])
            }),
        Some(ProceduralSurfaceDefinition::AxisRevolution(payload)) => [
            Some([0.0, std::f64::consts::TAU]),
            curve_parameter_domain(index, payload.directrix()),
        ],
        Some(ProceduralSurfaceDefinition::Extrusion(payload)) => {
            [curve_parameter_domain(index, payload.directrix()), None]
        }
        Some(ProceduralSurfaceDefinition::LinearSweep(payload)) => {
            [curve_parameter_domain(index, payload.directrix()), None]
        }
        Some(ProceduralSurfaceDefinition::Replica { source, .. }) => {
            match index.surfaces(source.as_str(), StandardIndex) {
                Some(carrier) => surface_parameter_domains(ctx, index, source, &carrier.geometry)?,
                None => [None, None],
            }
        }
        _ => surface
            .solved()
            .map_or([None, None], solved_parameter_domains),
    })
}

fn solved_parameter_domains(mut surface: &SolvedSurfaceGeometry) -> [Option<[f64; 2]>; 2] {
    while let SolvedSurfaceGeometry::Transformed(placed) = surface {
        surface = placed.basis();
    }
    let SolvedSurfaceGeometry::Nurbs(nurbs) = surface else {
        return [None, None];
    };
    [
        nurbs_pcurve_parameter_domain(nurbs.u_degree(), nurbs.u_knots(), nurbs.u_count()),
        nurbs_pcurve_parameter_domain(nurbs.v_degree(), nurbs.v_knots(), nurbs.v_count()),
    ]
    .map(|domain| domain.map(IncreasingParameterInterval::endpoints))
}

/// The intervals that the document states for a use of `pcurve`, in the order
/// to try them: that of the use, that of the pcurve, that of its trim, then that
/// of the edge in each direction. The domain of the pcurve is not among them.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when the pcurve nests past the session's depth.
pub fn stated_intervals(
    ctx: &DecodeContext<'_>,
    pcurve: &Pcurve,
    use_range: Option<[f64; 2]>,
    edge_range: Option<[f64; 2]>,
) -> Result<Vec<[f64; 2]>, ResourceLimit> {
    let mut intervals = Vec::new();
    intervals.extend(use_range);
    intervals.extend(pcurve.parameter_range().map(FiniteVector::get));
    intervals.extend(pcurve.geometry.trim_range(ctx)?);
    if let Some([start, end]) = edge_range {
        intervals.extend([[start, end], [-start, -end]]);
    }
    Ok(intervals)
}

/// The curve that the trims of `pcurve` cut. A trim keeps its parameter.
#[must_use]
pub fn untrimmed(mut pcurve: &PcurveGeometry) -> &PcurveGeometry {
    while let PcurveGeometry::Trimmed(trimmed) = pcurve {
        pcurve = trimmed.basis();
    }
    pcurve
}

/// The parameter domain of [`untrimmed`] `pcurve`. A stale trim does not
/// bound it.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when the pcurve nests past the session's depth.
pub fn untrimmed_domain(
    ctx: &DecodeContext<'_>,
    pcurve: &PcurveGeometry,
) -> Result<Option<[f64; 2]>, ResourceLimit> {
    Ok(untrimmed(pcurve)
        .parameter_domain(ctx)?
        .map(IncreasingParameterInterval::endpoints))
}

/// Run `run` with a session that counts nesting: that of `admission`, else one
/// made here for a caller that holds none.
pub fn with_nesting<T>(
    admission: EvaluationAdmission<'_, '_>,
    run: impl FnOnce(&DecodeContext<'_>) -> T,
) -> T {
    match admission.nesting_context() {
        Some(ctx) => run(ctx),
        None => {
            let arena = DecodeArena::new();
            run(&DecodeContext::new(
                &arena,
                &DecodePolicy::default(),
                DecodeDepth::Design,
            ))
        }
    }
}

/// The intervals over which a search for the ends of a use of `pcurve` tries
/// it, in the order to try them: [`stated_intervals`], then
/// [`untrimmed_domain`]. A writer that holds no session counts the nesting of
/// the pcurve in one of its own.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when the pcurve nests past the depth.
pub fn candidate_intervals(
    admission: EvaluationAdmission<'_, '_>,
    pcurve: &Pcurve,
    use_range: Option<[f64; 2]>,
    edge_range: Option<[f64; 2]>,
) -> Result<Vec<[f64; 2]>, ResourceLimit> {
    with_nesting(admission, |ctx| {
        let mut intervals = stated_intervals(ctx, pcurve, use_range, edge_range)?;
        intervals.extend(untrimmed_domain(ctx, &pcurve.geometry)?);
        Ok(intervals)
    })
}

/// The interval of one use in a chain of several pcurve uses: the stated one,
/// else the trim of the pcurve.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when the pcurve nests past the session's depth.
pub fn chain_interval(
    ctx: &DecodeContext<'_>,
    pcurve: &Pcurve,
    use_: &PcurveUse,
) -> Result<Option<[f64; 2]>, ResourceLimit> {
    let stated = use_
        .parameter_range
        .map(DirectedParameterRange::endpoints)
        .or_else(|| pcurve.parameter_range().map(FiniteVector::get));
    match stated {
        Some(range) => Ok(Some(range)),
        None => pcurve.geometry.trim_range(ctx),
    }
}

/// The two pieces that lead from `from` to `to` through the closing point of a
/// closed curve whose domain is `[low, high]`.
#[must_use]
pub fn across_closing_point([low, high]: [f64; 2], [from, to]: [f64; 2]) -> [[f64; 2]; 2] {
    let [near, far] = if from < to { [low, high] } else { [high, low] };
    [[from, near], [far, to]]
}

/// The parameter halfway along [`across_closing_point`]'s two pieces.
#[must_use]
pub fn middle_across_closing_point(domain: [f64; 2], [from, to]: [f64; 2]) -> f64 {
    let [[_, near], [far, _]] = across_closing_point(domain, [from, to]);
    let before = (near - from).abs();
    let half = 0.5 * (before + (to - far).abs());
    if half <= before {
        from + half.copysign(near - from)
    } else {
        far + (half - before).copysign(to - far)
    }
}

/// Whether the images of the two ends of `domain`, a curve's parameter domain,
/// lie within `allowance` of one another.
///
/// # Errors
///
/// Returns the error of `point_at`.
pub fn closes<E>(
    [low, high]: [f64; 2],
    allowance: f64,
    mut point_at: impl FnMut(f64) -> Result<Option<Point3>, E>,
) -> Result<bool, E> {
    Ok(match (point_at(low)?, point_at(high)?) {
        (Some(first), Some(last)) => first.distance(last) <= allowance,
        _ => false,
    })
}

/// Whether an edge whose curve has its middle at `middle` runs over `interval`
/// of a closed curve with the domain `domain`, and not across the closing
/// point: the image of the middle of `interval` is nearer to `middle` than
/// that of [`middle_across_closing_point`].
///
/// # Errors
///
/// Returns the error of `point_at`.
pub fn follows_middle<E>(
    domain: [f64; 2],
    [from, to]: [f64; 2],
    middle: Point3,
    mut point_at: impl FnMut(f64) -> Result<Option<Point3>, E>,
) -> Result<bool, E> {
    let across = middle_across_closing_point(domain, [from, to]);
    Ok(match (point_at(from.midpoint(to))?, point_at(across)?) {
        (Some(direct), Some(other)) => middle.distance(direct) < middle.distance(other),
        _ => false,
    })
}

/// The parameter domain of a curve that states a bounded one.
#[must_use]
pub fn curve_parameter_domain(index: &ModelIndex<'_>, curve_id: &CurveId) -> Option<[f64; 2]> {
    let mut geometry = index
        .curves(curve_id.as_str(), StandardIndex)?
        .geometry
        .solved()?;
    while let SolvedCurveGeometry::Transformed(placed) = geometry {
        geometry = placed.basis();
    }
    match geometry {
        SolvedCurveGeometry::Circle(_)
        | SolvedCurveGeometry::Ellipse(_)
        | SolvedCurveGeometry::Nurbs(_) => geometry
            .closed_traversal_range()
            .map(IncreasingParameterInterval::endpoints),
        SolvedCurveGeometry::Polyline(polyline) => {
            let mut parameters = polyline.parameters()?;
            let lower = parameters.next()?.get();
            let upper = parameters.last().map_or(lower, FiniteReal::get);
            (lower < upper).then_some([lower, upper])
        }
        SolvedCurveGeometry::Transformed(_)
        | SolvedCurveGeometry::Line(_)
        | SolvedCurveGeometry::Parabola(_)
        | SolvedCurveGeometry::Hyperbola(_)
        | SolvedCurveGeometry::Degenerate(_)
        | SolvedCurveGeometry::Composite { .. }
        | SolvedCurveGeometry::Unknown { .. } => None,
    }
}

#[cfg(test)]
mod tests;
