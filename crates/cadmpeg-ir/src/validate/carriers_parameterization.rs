// SPDX-License-Identifier: Apache-2.0
//! Focused validation checks for carriers parameterization.

use crate::index::identities::BorrowedIdentities;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::document::CadIr;
use crate::geometry::carrier_use::{visit_uses, Carrier, CarrierUse};
use crate::geometry::pcurve::PcurveGeometry;
use crate::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use crate::report::{
    check::{Check, Finding},
    Severity,
};

const EPS_CARRIERS_PARAMETERIZATION_PERIODIC_PCURVE_SPAN: f64 = 1.0e-12;
const EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9: f64 = 1.0e-9;
const EPS_CARRIERS_PARAMETERIZATION_PARAMETER_IN_DOMAIN_E12: f64 = 1.0e-12;

/// The surfaces, curves, pcurves, and points of `ir`'s geometry that no
/// record reaches, as [`check_carrier_reachability`] reaches them. A
/// fragment states none, since its carriers may be reached from outside it.
pub(crate) fn unreached_carriers(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<std::collections::BTreeSet<String>, CodecError> {
    if ir.fragment {
        return Ok(std::collections::BTreeSet::new());
    }
    let mut findings = Vec::new();
    check_carrier_reachability(
        ctx,
        crate::native::view::NativeView::new(ir, None),
        &ir.geometry,
        &mut findings,
    )?;
    let orphan = crate::rule_name!("carriers_parameterization.orphan-carrier");
    Ok(findings
        .into_iter()
        .filter(|finding| finding.rule == orphan)
        .filter_map(|finding| finding.entity)
        .collect())
}

/// The carriers of a geometry by identity, and those a use reaches.
struct ReachedCarriers<'a> {
    carriers: BorrowedIdentities<'a, ReachedCarrier<'a>>,
    /// Curves reached whose own references are not visited yet.
    pending: Vec<&'a Curve>,
}

struct ReachedCarrier<'a> {
    reached: bool,
    /// The carrier, where it is a curve: a composite curve uses its segments.
    curve: Option<&'a Curve>,
}

impl<'a> ReachedCarriers<'a> {
    fn add(&mut self, id: &'a str, curve: Option<&'a Curve>, reached: bool) {
        self.carriers.insert(
            id,
            ReachedCarrier {
                reached: false,
                curve,
            },
        );
        if reached {
            self.reach(id);
        }
    }

    fn reach(&mut self, id: &str) {
        if let Some(carrier) = self.carriers.get_mut(id) {
            if !carrier.reached {
                carrier.reached = true;
                self.pending.extend(carrier.curve);
            }
        }
    }

    fn is_reached(&self, id: &str) -> bool {
        self.carriers.get(id).is_some_and(|carrier| carrier.reached)
    }
}

/// Every surface, curve, pcurve, and point carrier of `geometry` is reached:
/// by a record of `geometry`, or by an appearance binding, a presentation
/// layer item, or a native link of `view`'s document.
pub(super) fn check_carrier_reachability(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    view: crate::native::view::NativeView<'_>,
    geometry: &crate::document::Topology,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut carriers = ReachedCarriers {
        carriers: BorrowedIdentities::new(),
        pending: Vec::new(),
    };
    for surface in &geometry.surfaces {
        carriers.add(surface.id.as_str(), None, surface.source_object.is_some());
    }
    for curve in &geometry.curves {
        let reached = curve.source_object.is_some();
        carriers.add(curve.id.as_str(), Some(curve), reached);
    }
    // A native link reaches a surface or a curve. NativeLinks reports
    // malformed link fields; each source link is read here, so one malformed
    // record cannot erase the reach of the others.
    view.for_each(|_, arena, records| {
        if arena == "unknowns" {
            for record in records.records() {
                for link in record.links() {
                    carriers.reach(link.as_ref());
                }
            }
        }
    });
    for pcurve in &geometry.pcurves {
        carriers.add(pcurve.id.as_str(), None, false);
    }
    for point in &geometry.points {
        carriers.add(point.id.as_str(), None, point.source_object.is_some());
    }
    visit_uses(view.ir, geometry, |use_| {
        let (CarrierUse::Surface(id)
        | CarrierUse::Curve(id)
        | CarrierUse::Pcurve(id)
        | CarrierUse::Point(id)) = use_;
        carriers.reach(id);
    });
    let owners = BorrowedIdentities::build(|add| {
        for surface in &geometry.surfaces {
            if let Some(construction) = surface.geometry.procedural_construction() {
                add(construction.as_str(), surface.id.as_str());
            }
        }
        for curve in &geometry.curves {
            if let Some(construction) = curve.geometry.procedural_construction() {
                add(construction.as_str(), curve.id.as_str());
            }
        }
    });
    let constructions = (geometry
        .procedural_surfaces
        .iter()
        .map(Carrier::ProceduralSurface))
    .chain(
        geometry
            .procedural_curves
            .iter()
            .map(Carrier::ProceduralCurve),
    );
    for construction in constructions {
        if let Some(owner) = owners.get_unique(construction.id().as_str()) {
            carriers.reach(owner);
        }
        construction.visit_references(ctx, &mut |id| {
            carriers.reach(id);
            Ok(())
        })?;
    }
    while let Some(curve) = carriers.pending.pop() {
        Carrier::Curve(curve).visit_references(ctx, &mut |id| {
            carriers.reach(id);
            Ok(())
        })?;
    }
    macro_rules! check_orphans {
        ($arena:ident, $kind:literal) => {
            for entity in &geometry.$arena {
                let id = entity.id.as_str();
                if !carriers.is_reached(id) {
                    super::record_finding(
                        findings,
                        Check::CarrierReachability,
                        Severity::Error,
                        Some(id),
                        crate::rule!(
                            "carriers_parameterization.orphan-carrier",
                            "orphan {} carrier",
                            $kind
                        ),
                    );
                }
            }
        };
    }
    check_orphans!(surfaces, "surface");
    check_orphans!(curves, "curve");
    check_orphans!(pcurves, "pcurve");
    check_orphans!(points, "point");

    Ok(())
}

pub(super) fn check_parameter_domains(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    findings: &mut Vec<Finding>,
) -> Result<(), cadmpeg_core::CodecError> {
    let curves = crate::index::identities::BorrowedIdentities::build(|add| {
        for curve in &ir.geometry.curves {
            add(curve.id.as_str(), &curve.geometry);
        }
    });
    let subset_spans = crate::index::identities::BorrowedIdentities::build(|add| {
        for procedural in &ir.geometry.procedural_curves {
            if let crate::geometry::procedural_curves::ProceduralCurveDefinition::Subset(subset) =
                procedural.definition()
            {
                add(procedural.id.as_str(), subset.parameter_range());
            }
        }
    });
    for edge in &ir.geometry.edges {
        let Some([start, end]) = edge.param_range().map(crate::units::FiniteVector::get) else {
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
                    crate::rule!(
                        "carriers_parameterization.edge-parameter-range-outside-local-domain",
                        "edge parameter range [{start}, {end}] is outside the local domain \
                         [0, {span}] of its subset curve"
                    ),
                );
                // One finding per range: the subset's local domain is the one
                // its construction states, so its cache is not tested again.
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
                    // Canonical periodic domain: the start angle wrapped into
                    // one turn, the sweep at most a full turn. An arc crossing
                    // the seam ends past `τ`. A full-period edge retains
                    // its serialized phase, which may use any equivalent
                    // angular branch.
                    let sweep = end - start;
                    let full_period = (sweep - tau).abs()
                        < EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9;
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
                crate::rule!(
                    "carriers_parameterization.edge-parameter-range-outside-canonical-carrier",
                    "edge parameter range is outside its canonical carrier domain"
                ),
            );
        }
    }
    let pcurves = crate::index::identities::BorrowedIdentities::build(|add| {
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
                    crate::rule!(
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
                        crate::rule!(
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
                .map(crate::geometry::procedural_curves::DirectedParameterRange::endpoints)
            else {
                continue;
            };
            let geometry = pcurves.get(use_.pcurve.as_str()).copied();
            let mut valid = geometry.is_some();
            if let Some(geometry) = geometry {
                let domain = geometry
                    .parameter_domain(ctx)?
                    .map(crate::topology::IncreasingParameterInterval::endpoints);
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
                    crate::rule!(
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
) -> Result<Option<crate::topology::IncreasingParameterInterval>, cadmpeg_core::decode::ResourceLimit>
{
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
    crate::topology::IncreasingParameterInterval::new(domain)
        .zip(crate::topology::IncreasingParameterInterval::new([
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

/// Whether a parameter range lies in the domain of the geometry that
/// evaluates `curve`: a procedural carrier's cache, through every placement's
/// basis. A NURBS evaluates over its knot domain and a polyline between its
/// first and last sample parameters; the other kinds evaluate at every finite
/// parameter.
fn curve_range_in_domain(
    curve: &CurveGeometry,
    start: f64,
    end: f64,
    relative_tolerance: f64,
) -> bool {
    let mut evaluated = curve.solved();
    while let Some(SolvedCurveGeometry::Transformed(placed)) = evaluated {
        evaluated = Some(placed.basis());
    }
    match evaluated {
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
            [start, end]
                .into_iter()
                .all(|value| crate::math::parameter_in_domain(value, span, relative_tolerance))
        }
        _ => true,
    }
}

/// Whether a parameter range lies in a NURBS carrier's knot domain.
///
/// A periodic carrier admits any range no wider than one period, so a range
/// that crosses the seam is valid. A non-periodic carrier admits each end
/// within `relative_tolerance` of the domain width.
fn nurbs_range_in_domain(
    nurbs: &crate::geometry::nurbs::NurbsCurve,
    start: f64,
    end: f64,
    relative_tolerance: f64,
) -> bool {
    crate::eval::nurbs_curve_parameter_domain(nurbs).is_some_and(|domain| {
        let [lower, upper] = domain.endpoints();
        if !nurbs.periodic() {
            return crate::math::parameter_in_domain(start, [lower, upper], relative_tolerance)
                && crate::math::parameter_in_domain(end, [lower, upper], relative_tolerance);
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
            crate::topology::IncreasingParameterInterval::new([start, end]).is_some_and(|range| {
                range
                    .scaled_span()
                    .quotient(domain.scaled_span())
                    .is_ok_and(|ratio| {
                        ratio.get()
                            <= 1.0 + EPS_CARRIERS_PARAMETERIZATION_CHECK_PARAMETER_DOMAINS_E9
                    })
            })
        }
    })
}

fn parameter_in_domain(value: f64, domain: [f64; 2]) -> bool {
    crate::math::parameter_in_domain(
        value,
        domain,
        EPS_CARRIERS_PARAMETERIZATION_PARAMETER_IN_DOMAIN_E12,
    )
}

/// Whether a carrier that states no parameter domain is defective.
///
/// [`PcurveGeometry::parameter_domain`] answers `None`
/// for two different reasons, and only one of them is a defect. An analytic
/// carrier has no bounded domain because it has none to state. A NURBS carrier
/// always has one, so a `None` there means the knot vector cannot yield an
/// evaluable interval and any declared use range over it is unusable.
///
/// The three nesting carriers keep their basis's answer. A placement and an
/// offset keep the basis's parameterization outright. A trim reaches this
/// question only with equal endpoints, where it states no interval of its own
/// and the basis's parameterization governs — the same fallback
/// `PcurveGeometry::parameter_domain` takes. So an unusable NURBS is reported under any
/// mixture of wrappers exactly as it is reported bare.
///
/// The match is exhaustive, so a new pcurve variant states its answer here.
/// Each nested carrier visit counts against the caller session's recursion depth.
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
