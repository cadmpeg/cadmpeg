// SPDX-License-Identifier: Apache-2.0
//! Focused validation checks for carriers parameterization.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::queries::carrier_use::{unreached, CarrierUse};
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

const EPS_CARRIERS_PARAMETERIZATION_PERIODIC_PCURVE_SPAN: f64 = 1.0e-12;
const EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9: f64 = 1.0e-9;
const EPS_CARRIERS_PARAMETERIZATION_PARAMETER_IN_DOMAIN_E12: f64 = 1.0e-12;

pub(super) fn check_carrier_reachability(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    view: cadmpeg_ir::document::native_view::NativeView<'_>,
    geometry: &cadmpeg_ir::brep::Topology,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    for carrier in unreached(ctx, view, geometry)? {
        let (id, kind) = match carrier {
            CarrierUse::Surface(id) => (id, "surface"),
            CarrierUse::Curve(id) => (id, "curve"),
            CarrierUse::Pcurve(id) => (id, "pcurve"),
            CarrierUse::Point(id) => (id, "point"),
        };
        super::record_finding(
            findings,
            Check::CarrierReachability,
            Severity::Error,
            Some(id),
            cadmpeg_ir::rule!(
                "carriers_parameterization.orphan-carrier",
                "orphan {} carrier",
                kind
            ),
        );
    }
    Ok(())
}

pub(super) fn check_parameter_domains(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    let curves = cadmpeg_ir::index::identities::BorrowedIdentities::build(|add| {
        for curve in &ir.geometry.curves {
            add(curve.id.as_str(), &curve.geometry);
        }
    });
    let subset_spans = cadmpeg_ir::index::identities::BorrowedIdentities::build(|add| {
        for procedural in &ir.geometry.procedural_curves {
            if let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Subset(
                subset,
            ) = procedural.definition()
            {
                add(procedural.id.as_str(), subset.parameter_range());
            }
        }
    });
    for edge in &ir.geometry.edges {
        let Some([start, end]) = edge
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get)
        else {
            continue;
        };
        let subset_span = edge
            .curve()
            .and_then(|id| curves.get(id.as_str()))
            .and_then(|geometry| geometry.procedural_construction())
            .and_then(|construction| subset_spans.get(construction.as_str()))
            .map(|range| {
                let [first, last] = range.endpoints();
                last - first
            });
        if let Some(span) = subset_span {
            let tolerance =
                EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9 * span.abs().max(1.0);
            if start < -tolerance || end > span + tolerance {
                super::record_finding(
                    findings,
                    Check::ParameterDomain,
                    Severity::Error,
                    Some(edge.id.as_str()),
                    cadmpeg_ir::rule!(
                        "carriers_parameterization.edge-parameter-range-outside-local-domain",
                        "edge parameter range [{start}, {end}] is outside the local domain \
                         [0, {span}] of its subset curve"
                    ),
                );
                continue;
            }
        }
        let mut valid = true;
        let curve = match edge.curve() {
            Some(id) => curves.get(id.as_str()).copied(),
            None => None,
        };
        if let Some(curve) = curve {
            let tau = std::f64::consts::TAU;
            match curve {
                CurveGeometry::Solved(
                    SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_),
                ) => {
                    let sweep = end - start;
                    let full_period = cadmpeg_ir::eval::edge_range::is_full_turn(sweep);
                    valid &= sweep
                        <= tau + EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9
                        && (full_period || (0.0..tau).contains(&start));
                }
                _ => {
                    valid &= curve_range_in_domain(
                        curve,
                        start,
                        end,
                        EPS_CARRIERS_PARAMETERIZATION_PARAMETER_IN_DOMAIN_E12,
                    );
                }
            }
        }
        if !valid {
            super::record_finding(
                findings,
                Check::ParameterDomain,
                Severity::Error,
                Some(edge.id.as_str()),
                cadmpeg_ir::rule!(
                    "carriers_parameterization.edge-parameter-range-outside-canonical-carrier",
                    "edge parameter range is outside its canonical carrier domain"
                ),
            );
        }
    }
    let pcurves = cadmpeg_ir::index::identities::BorrowedIdentities::build(|add| {
        for pcurve in &ir.geometry.pcurves {
            add(pcurve.id.as_str(), &pcurve.geometry);
        }
    });
    for coedge in &ir.geometry.coedges {
        if let Some(use_curve) = &coedge.use_curve {
            let [start, end] = use_curve.parameter_range.endpoints();
            match curves.get(use_curve.curve.as_str()).copied() {
                None => super::record_finding(
                    findings,
                    Check::ParameterDomain,
                    Severity::Error,
                    Some(coedge.id.as_str()),
                    cadmpeg_ir::rule!(
                        "carriers_parameterization.coedge-use-curve-names-no-curve",
                        "coedge use-curve names no curve carrier"
                    ),
                ),
                Some(curve)
                    if !curve_range_in_domain(
                        curve,
                        start,
                        end,
                        EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9,
                    ) =>
                {
                    super::record_finding(
                        findings,
                        Check::ParameterDomain,
                        Severity::Error,
                        Some(coedge.id.as_str()),
                        cadmpeg_ir::rule!(
                            "carriers_parameterization.coedge-use-curve-range-outside-carrier",
                            "coedge use-curve range [{start}, {end}] is outside its carrier domain"
                        ),
                    );
                }
                Some(_) => {}
            }
        }
        for use_ in &coedge.pcurves {
            let Some([start, end]) = use_
                .parameter_range
                .map(cadmpeg_ir::scalar::DirectedParameterRange::endpoints)
            else {
                continue;
            };
            let geometry = pcurves.get(use_.pcurve.as_str()).copied();
            let mut valid = geometry.is_some();
            if let Some(geometry) = geometry {
                let domain = geometry
                    .parameter_domain(ctx)?
                    .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints);
                match domain {
                    Some(domain) if periodic_pcurve_domain(ctx, geometry)?.is_some() => {
                        valid &= periodic_pcurve_range_in_domain(start, end, domain);
                    }
                    Some([lower, upper]) => {
                        valid &= [start, end]
                            .into_iter()
                            .all(|value| parameter_in_domain(value, [lower, upper]));
                    }
                    None if pcurve_requires_bounded_domain(ctx, geometry)? => {
                        valid = false;
                    }
                    None => {}
                }
            }
            if !valid {
                super::record_finding(
                    findings,
                    Check::ParameterDomain,
                    Severity::Error,
                    Some(coedge.id.as_str()),
                    cadmpeg_ir::rule!(
                        "carriers_parameterization.coedge-pcurve-range-outside-carrier-domain",
                        "coedge pcurve range is outside its carrier domain"
                    ),
                );
            }
        }
    }
    Ok(())
}

fn periodic_pcurve_domain(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &PcurveGeometry,
) -> Result<
    Option<cadmpeg_ir::scalar::IncreasingParameterInterval>,
    cadmpeg_core::decode::ResourceLimit,
> {
    let _depth = ctx.enter_nested_limit("pcurve periodic domain nesting")?;
    Ok(match geometry {
        PcurveGeometry::Nurbs { nurbs } if nurbs.periodic() => geometry.parameter_domain(ctx)?,
        PcurveGeometry::PolarNurbs { nurbs } if nurbs.periodic() => {
            geometry.parameter_domain(ctx)?
        }
        PcurveGeometry::Transformed(placed) => periodic_pcurve_domain(ctx, placed.basis())?,
        PcurveGeometry::Offset(offset) => periodic_pcurve_domain(ctx, offset.basis())?,
        PcurveGeometry::Trimmed(trimmed)
            if trimmed.parameter_range().endpoints()[0]
                == trimmed.parameter_range().endpoints()[1] =>
        {
            periodic_pcurve_domain(ctx, trimmed.basis())?
        }
        _ => None,
    })
}

fn periodic_pcurve_range_in_domain(start: f64, end: f64, domain: [f64; 2]) -> bool {
    cadmpeg_ir::scalar::IncreasingParameterInterval::new(domain)
        .zip(cadmpeg_ir::scalar::IncreasingParameterInterval::new([
            start.min(end),
            start.max(end),
        ]))
        .is_some_and(|(domain, range)| {
            range
                .scaled_span()
                .quotient(domain.scaled_span())
                .is_ok_and(|ratio| {
                    ratio.get() <= 1.0 + EPS_CARRIERS_PARAMETERIZATION_PERIODIC_PCURVE_SPAN
                })
        })
}

fn curve_range_in_domain(
    curve: &CurveGeometry,
    start: f64,
    end: f64,
    relative_tolerance: f64,
) -> bool {
    match curve.solved().map(SolvedCurveGeometry::unplaced) {
        Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
            nurbs_range_in_domain(nurbs, start, end, relative_tolerance)
        }
        Some(SolvedCurveGeometry::Polyline(polyline)) => {
            let (Some(first), Some(last)) = (
                polyline.parameter_at(0),
                polyline
                    .point_count()
                    .checked_sub(1)
                    .and_then(|index| polyline.parameter_at(index)),
            ) else {
                return true;
            };
            let span = [first.get().min(last.get()), first.get().max(last.get())];
            [start, end].into_iter().all(|value| {
                cadmpeg_ir::scalar::parameter_in_domain(value, span, relative_tolerance)
            })
        }
        _ => true,
    }
}

fn nurbs_range_in_domain(
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    start: f64,
    end: f64,
    relative_tolerance: f64,
) -> bool {
    cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs).is_some_and(|domain| {
        let [lower, upper] = domain.endpoints();
        if !nurbs.periodic() {
            return cadmpeg_ir::scalar::parameter_in_domain(
                start,
                [lower, upper],
                relative_tolerance,
            ) && cadmpeg_ir::scalar::parameter_in_domain(
                end,
                [lower, upper],
                relative_tolerance,
            );
        }
        let period = upper - lower;
        let tolerance = EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9
            .max(period.abs() * EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9);
        let span = end - start;
        let allowed = period + tolerance;
        if span.is_finite() && allowed.is_finite() {
            span <= allowed
        } else if start >= end {
            true
        } else {
            cadmpeg_ir::scalar::IncreasingParameterInterval::new([start, end]).is_some_and(
                |range| {
                    range
                        .scaled_span()
                        .quotient(domain.scaled_span())
                        .is_ok_and(|ratio| {
                            ratio.get()
                                <= 1.0 + EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9
                        })
                },
            )
        }
    })
}

fn parameter_in_domain(value: f64, domain: [f64; 2]) -> bool {
    cadmpeg_ir::scalar::parameter_in_domain(
        value,
        domain,
        EPS_CARRIERS_PARAMETERIZATION_PARAMETER_IN_DOMAIN_E12,
    )
}

fn pcurve_requires_bounded_domain(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &PcurveGeometry,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let _depth = ctx.enter_nested_limit("pcurve bounded domain nesting")?;

    Ok(match geometry {
        PcurveGeometry::Nurbs { .. } | PcurveGeometry::PolarNurbs { .. } => true,
        PcurveGeometry::Transformed(placed) => pcurve_requires_bounded_domain(ctx, placed.basis())?,
        PcurveGeometry::Trimmed(trimmed_pcurve) => {
            pcurve_requires_bounded_domain(ctx, trimmed_pcurve.basis())?
        }
        PcurveGeometry::Offset(offset_pcurve) => {
            pcurve_requires_bounded_domain(ctx, offset_pcurve.basis())?
        }
        PcurveGeometry::Line(_) => false,
        PcurveGeometry::SphericalGreatCircle(_) => false,
        PcurveGeometry::Circle(_) => false,
        PcurveGeometry::Ellipse(_) => false,
        PcurveGeometry::Harmonic(_) => false,
        PcurveGeometry::Parabola(_) => false,
        PcurveGeometry::Hyperbola(_) => false,
        PcurveGeometry::Hyperbolic(_) => false,
        PcurveGeometry::PolarHarmonic(_) => false,
    })
}

#[cfg(test)]
mod tests;
