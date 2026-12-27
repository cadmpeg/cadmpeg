// SPDX-License-Identifier: Apache-2.0
//! Geometric consistency checks: evaluated carrier geometry must land on the
//! topology it supports.

use std::collections::BTreeMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::ModelEvaluationPass;
use cadmpeg_ir::eval::carrier_ends::{
    compared_chunks, construction_witness, curve_owners, magnitude, measured_point,
    pcurve_image_comparisons, procedural_support_allowance, support_contract_parameters,
    visit_support_failures, worse_mismatch, ConstructionWitness, CurveEndComparisons, MeasuredEnds,
    PassEvaluator, SideAllowance, SupportEndpointContract,
};
use cadmpeg_ir::eval::end_order::{EndMisses, EndOrder};
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::units::{binding_allowance, coincidence_allowance, tolerance_in_force};

use cadmpeg_ir::index::identities::BorrowedIdentities;

pub(super) fn check_surface_curve_fit_home(ir: &CadIr, findings: &mut Vec<Finding>) {
    for procedural in &ir.geometry.procedural_curves {
        let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceCurve {
            family,
            fit_tolerance: Some(_),
        } = procedural.definition()
        else {
            continue;
        };
        if !family.has_cache_first_tail() {
            continue;
        }
        super::record_finding(
            findings,
            Check::GeometricConsistency,
            Severity::Error,
            Some(procedural.id.as_str()),
            cadmpeg_ir::rule!(
                "geometry_consistency.surface-curve-states-fit-tolerance-and-cache-first-tail",
                "a surface curve states a fit tolerance and a cache-first tail"
            ),
        );
    }
}

pub(super) fn check_procedural_support_consistency(
    ctx: &DecodeContext<'_>,
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    evaluations: &ModelEvaluationPass,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let ir = index.ir();
    let model = PassEvaluator {
        index,
        pass: evaluations,
    };
    let curves = BorrowedIdentities::build(|add| {
        for curve in &ir.geometry.curves {
            add(curve.id.as_str(), &curve.geometry);
        }
    });
    let owners = curve_owners(ir);
    let curve_fits = BorrowedIdentities::build(|add| {
        for curve in &ir.geometry.procedural_curves {
            if let Some(owner) = owners.get_unique(curve.id.as_str()) {
                add(
                    owner.as_str(),
                    curve.cache_fit_tolerance().map(FitTolerance::get),
                );
            }
        }
    });
    for procedural in &ir.geometry.procedural_curves {
        let Some(owner) = owners.get_unique(procedural.id.as_str()).copied() else {
            continue;
        };
        let solved_fit = procedural.cache_fit_tolerance().map(FitTolerance::get);
        if let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::TolerantIntersection {
            construction: intersection,
            parameterization: Some(parameterization),
            ..
        } = procedural.definition()
        {
            let endpoints = intersection.endpoints();
            let tolerance = intersection.tolerance().get();

            let evaluated = parameterization
                .parameter_range()
                .endpoints()
                .map(|parameter| model.curve_point(ctx, owner, parameter));
            if evaluated
                .iter()
                .any(|evaluation| matches!(evaluation, Err(EvaluationFailure::WorkExhausted)))
            {
                continue;
            }
            let [start, end] = evaluated.map(measured_point);
            let [Some(start), Some(end)] = [start?, end?] else {
                super::record_finding(
                    findings,
                    Check::GeometricConsistency,
                    Severity::Warning,
                    Some(procedural.id.as_str()),
                    cadmpeg_ir::rule!("geometry_consistency.charted-tolerant-intersection-does-not-evaluate", 
                        "charted tolerant intersection does not evaluate at both endpoints"
                    ),
                );
                continue;
            };
            let mismatch = worse_mismatch(
                Point3::distance(start, endpoints[0].get()),
                Point3::distance(end, endpoints[1].get()),
            );
            let bound = coincidence_allowance(
                tolerance,
                &[solved_fit],
                magnitude(&[start, end, endpoints[0].get(), endpoints[1].get()]),
            );
            if !mismatch.is_finite() || mismatch > bound {
                super::record_finding(
                    findings,
                    Check::GeometricConsistency,
                    Severity::Warning,
                    Some(procedural.id.as_str()),
                    cadmpeg_ir::rule!("geometry_consistency.charted-tolerant-intersection-misses-endpoint-witnesses", 
                        "charted tolerant intersection misses its endpoint witnesses by \
                         {mismatch:.6}"
                    ),
                );
            }
            continue;
        }
        if let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceOffset(
            definition_payload,
        ) = procedural.definition()
        {
            let context = definition_payload.context();
            let base = definition_payload.base();
            let base_endpoints = definition_payload.base_endpoints();
            let offset = definition_payload.distance().get();
            let Some(solved_curve) = curves.get(owner.as_str()) else {
                continue;
            };
            let (solved_parameters, parameters) =
                support_contract_parameters(index, owner.as_str(), context);
            let solved = solved_parameters.map(|parameter| {
                measured_point(cadmpeg_ir::eval::decode::curve_point(
                    ctx,
                    solved_curve,
                    parameter,
                ))
            });
            let [Some(solved_start), Some(solved_end)] = [solved[0]?, solved[1]?] else {
                continue;
            };
            let witness = construction_witness(context, parameters, |parameter| {
                measured_point(cadmpeg_ir::eval::decode::curve_point(
                    ctx,
                    solved_curve,
                    parameter,
                ))
            })?;
            let base_fit = curve_fits.get(base.as_str()).copied().flatten();
            let Some(base) = curves.get(base.as_str()) else {
                continue;
            };
            let base = base_endpoints.map(|parameter| match parameter {
                Some(parameter) => measured_point(cadmpeg_ir::eval::decode::curve_point(
                    ctx,
                    base,
                    parameter.get(),
                )),
                None => Ok(None),
            });
            let [Some(base_start), Some(base_end)] = [base[0]?, base[1]?] else {
                check_support_sides(
                    ctx,
                    (context, None, parameters, witness),
                    SupportEndpointContract::Offset {
                        endpoints: [solved_start, solved_end],
                        distance: offset.abs(),
                    },
                    model,
                    SideAllowance::validation(ir.tolerances.linear, solved_fit, solved_fit),
                    procedural.id.as_str(),
                    findings,
                )?;
                continue;
            };
            let construction = context.parameter_range().endpoints();
            let [witness_start, witness_end] = if parameters == construction {
                [solved_start, solved_end]
            } else {
                let witnesses = construction.map(|parameter| {
                    measured_point(cadmpeg_ir::eval::decode::curve_point(
                        ctx,
                        solved_curve,
                        parameter,
                    ))
                });
                let [Some(start), Some(end)] = [witnesses[0]?, witnesses[1]?] else {
                    continue;
                };
                [start, end]
            };
            let offset_mismatch = worse_mismatch(
                (Point3::distance(witness_start, base_start) - offset.abs()).abs(),
                (Point3::distance(witness_end, base_end) - offset.abs()).abs(),
            );
            let bound = coincidence_allowance(
                ir.tolerances.linear.get(),
                &[solved_fit, base_fit],
                magnitude(&[witness_start, witness_end, base_start, base_end]),
            )
            .max(procedural_support_allowance(
                ir.tolerances.linear,
                solved_fit,
            ));
            if !offset_mismatch.is_finite() || offset_mismatch > bound {
                super::record_finding(
                    findings,
                    Check::GeometricConsistency,
                    Severity::Warning,
                    Some(procedural.id.as_str()),
                    cadmpeg_ir::rule!(
                        "geometry_consistency.surface-offset-solved-curve-misses-base",
                        "surface-offset solved curve misses its base offset distance by \
                         {offset_mismatch:.6}"
                    ),
                );
            }
            let (contract, constrained) = if parameters == construction {
                (
                    SupportEndpointContract::Coincident([base_start, base_end]),
                    base_fit,
                )
            } else {
                (
                    SupportEndpointContract::Offset {
                        endpoints: [solved_start, solved_end],
                        distance: offset.abs(),
                    },
                    solved_fit,
                )
            };
            check_support_sides(
                ctx,
                (context, None, parameters, witness),
                contract,
                model,
                SideAllowance::validation(ir.tolerances.linear, constrained, solved_fit),
                procedural.id.as_str(),
                findings,
            )?;
            continue;
        }
        let (context, third) = match procedural.definition() {
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Law { context, .. } => {
                (std::borrow::Cow::Borrowed(context), None)
            }
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Intersection { context, .. } => {
                (std::borrow::Cow::Borrowed(context), None)
            }
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Silhouette(definition_payload) => (
                std::borrow::Cow::Borrowed(definition_payload.context()),
                None,
            ),
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Projection(definition_payload) => {
                let context = definition_payload.context();

                (std::borrow::Cow::Borrowed(context), None)
            }
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::TwoSidedOffset(definition_payload) => {
                let context = definition_payload.context();
                {
                    (std::borrow::Cow::Borrowed(context), None)
                }
            }
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceCurve { family, .. } => {
                (std::borrow::Cow::Borrowed(family.context()), None)
            }
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Spring(definition_payload) => (
                std::borrow::Cow::Borrowed(definition_payload.support_context()),
                None,
            ),
            cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::ThreeSurfaceIntersection(
                definition_payload,
            ) => {
                let context = definition_payload.context();
                let third = definition_payload.third();
                (std::borrow::Cow::Borrowed(context), Some(third))
            }
            _ => continue,
        };
        let Some(curve) = curves.get(owner.as_str()) else {
            continue;
        };
        let (solved_parameters, parameters) =
            support_contract_parameters(index, owner.as_str(), &context);
        let solved = solved_parameters.map(|parameter| {
            measured_point(cadmpeg_ir::eval::decode::curve_point(ctx, curve, parameter))
        });
        let [Some(solved_start), Some(solved_end)] = [solved[0]?, solved[1]?] else {
            continue;
        };
        let witness = construction_witness(&context, parameters, |parameter| {
            measured_point(cadmpeg_ir::eval::decode::curve_point(ctx, curve, parameter))
        })?;
        check_support_sides(
            ctx,
            (&context, third, parameters, witness),
            SupportEndpointContract::Coincident([solved_start, solved_end]),
            model,
            SideAllowance::validation(ir.tolerances.linear, solved_fit, solved_fit),
            procedural.id.as_str(),
            findings,
        )?;
    }
    Ok(())
}

fn check_support_sides(
    ctx: &DecodeContext<'_>,
    supports: (
        &cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext,
        Option<&cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide>,
        [f64; 2],
        Option<ConstructionWitness>,
    ),
    contract: SupportEndpointContract,
    model: PassEvaluator<'_, '_>,
    allowance: SideAllowance,
    entity: &str,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    visit_support_failures(
        ctx,
        supports,
        contract,
        model,
        allowance,
        |side_index, mismatch| {
            super::record_finding(
                findings,
                Check::GeometricConsistency,
                Severity::Warning,
                Some(entity),
                cadmpeg_ir::rule!("geometry_consistency.procedural-support-side-misses-endpoint-distance", 
                "procedural support side {side_index} misses its endpoint distance contract by \
                 {mismatch:.6}"
            ),
            );
        },
    )
}

fn carrier_is_open(
    ctx: &DecodeContext<'_>,
    geometry: &cadmpeg_ir::geometry::CurveGeometry,
    domain: Option<[f64; 2]>,
    bound: impl Fn([Point3; 2]) -> f64,
) -> Result<bool, CodecError> {
    if let Some([start_t, end_t]) = domain {
        let (Some(at_start), Some(at_end)) = (
            measured_point(cadmpeg_ir::eval::decode::curve_point(
                ctx, geometry, start_t,
            ))?,
            measured_point(cadmpeg_ir::eval::decode::curve_point(ctx, geometry, end_t))?,
        ) else {
            return Ok(false);
        };
        return Ok(!cadmpeg_ir::eval::curve_endpoints_coincident(
            [at_start, at_end],
            bound([at_start, at_end]),
        ));
    }
    Ok(matches!(
        geometry.solved(),
        Some(
            SolvedCurveGeometry::Line(_)
                | SolvedCurveGeometry::Parabola(_)
                | SolvedCurveGeometry::Hyperbola(_)
        )
    ))
}

pub(super) fn vertexless_edge_on_open_carrier(
    ctx: &DecodeContext<'_>,
    linear: cadmpeg_ir::scalar::PositiveLength,
    edge: &cadmpeg_ir::topology::Edge,
    curve: &cadmpeg_ir::geometry::Curve,
    cache_fit_tolerance: Option<cadmpeg_ir::geometry::legacy_cache::FitTolerance>,
) -> Result<bool, CodecError> {
    if edge.param_range().is_some() {
        return Ok(false);
    }
    let in_force = tolerance_in_force(
        linear,
        &[edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get)],
    );
    let fit = cache_fit_tolerance.map(FitTolerance::get);
    let binding = binding_allowance(
        linear,
        &[
            edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
            fit,
        ],
    );
    carrier_is_open(
        ctx,
        &curve.geometry,
        cadmpeg_ir::eval::edge_range::bounded_domain(curve),
        |ends| coincidence_allowance(in_force, &[fit], magnitude(&ends)).max(binding),
    )
}

pub(super) fn check_edge_endpoint_consistency(
    ctx: &DecodeContext<'_>,
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    findings: &mut Vec<Finding>,
    workers: Option<usize>,
) -> Result<(), CodecError> {
    check_endpoints_on(
        ctx,
        index,
        findings,
        workers.unwrap_or_else(cadmpeg_core::parallelism),
    )
}

fn check_endpoints_on(
    ctx: &DecodeContext<'_>,
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    findings: &mut Vec<Finding>,
    workers: usize,
) -> Result<(), CodecError> {
    let ir = index.ir();
    let widened = BTreeMap::new();
    let comparisons = CurveEndComparisons::new(index, &widened);
    compared_chunks(
        ctx,
        workers,
        &ir.geometry.edges,
        256,
        |ctx, edges, found| check_edges(ctx, &comparisons, edges, found),
        |found| findings.extend(found),
    )?;
    compared_chunks(
        ctx,
        workers,
        &ir.geometry.coedges,
        256,
        |ctx, coedges, found| check_coedges(ctx, &comparisons, coedges, found),
        |found| findings.extend(found),
    )
}

fn check_edges<'ir>(
    ctx: &DecodeContext<'_>,
    comparisons: &CurveEndComparisons<'_, 'ir>,
    edges: &'ir [cadmpeg_ir::topology::Edge],
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let ir = comparisons.index.ir();
    for edge in edges {
        let Some(curve) = edge.curve().and_then(|curve| comparisons.curve(curve)) else {
            continue;
        };
        let Some(ends) = &edge.ends else {
            if vertexless_edge_on_open_carrier(
                ctx,
                ir.tolerances.linear,
                edge,
                curve,
                comparisons.fit(curve),
            )? {
                super::record_finding(
                    findings,
                    Check::GeometricConsistency,
                    Severity::Error,
                    Some(edge.id.as_str()),
                    cadmpeg_ir::rule!(
                        "geometry_consistency.edge-no-vertex-lies-open-carrier",
                        "edge with no vertex lies on an open carrier curve"
                    ),
                );
            }
            continue;
        };
        if edge.param_range().is_some() {
            if let Some(comparison) = comparisons.edge(ctx, edge)? {
                if !comparison.agrees {
                    let mismatch = comparison.mismatch;
                    super::record_finding(
                        findings,
                        Check::GeometricConsistency,
                        Severity::Error,
                        Some(edge.id.as_str()),
                        cadmpeg_ir::rule!(
                            "geometry_consistency.edge-curve-endpoints-miss-edge-vertex",
                            "edge curve endpoints miss the edge's vertex positions by {mismatch:.6}"
                        ),
                    );
                }
            }
            continue;
        }
        let Some(domain) = comparisons.domains.get(curve.id.as_str()).copied() else {
            continue;
        };
        let Some(MeasuredEnds {
            at: [at_start, at_end],
            vertices: [start, end],
            bound,
        }) = comparisons.measure(
            ctx,
            edge,
            curve,
            [ends.start.as_str(), ends.end.as_str()],
            domain,
        )?
        else {
            continue;
        };
        let misses = EndMisses::new([at_start, at_end], [start, end]);
        let open = !cadmpeg_ir::eval::curve_endpoints_coincident([at_start, at_end], bound);
        if open && misses.within(bound) == Some(EndOrder::Against) {
            let reversed_mismatch = misses.against;
            super::record_finding(
                findings,
                Check::GeometricConsistency,
                Severity::Error,
                Some(edge.id.as_str()),
                cadmpeg_ir::rule!("geometry_consistency.edge-runs-against-curve-start-vertex",
                    "edge runs against its curve: its start vertex is at the curve's end and its end vertex at its start, within {reversed_mismatch:.6}"
                ),
            );
        }
    }
    Ok(())
}

fn check_coedges<'ir>(
    ctx: &DecodeContext<'_>,
    comparisons: &CurveEndComparisons<'_, 'ir>,
    coedges: &'ir [cadmpeg_ir::topology::Coedge],
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    for coedge in coedges {
        let Some(comparison) = comparisons.coedge(ctx, coedge)? else {
            continue;
        };
        if !comparison.agrees {
            let mismatch = comparison.mismatch;
            super::record_finding(
                findings,
                Check::GeometricConsistency,
                Severity::Error,
                Some(coedge.id.as_str()),
                cadmpeg_ir::rule!(
                    "geometry_consistency.coedge-use-curve-endpoints-miss-traversal",
                    "coedge use-curve endpoints miss the traversal vertices by {mismatch:.6}"
                ),
            );
        }
    }
    Ok(())
}

pub(super) fn check_pcurve_surface_consistency(
    ctx: &DecodeContext<'_>,
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    evaluations: &ModelEvaluationPass,
    findings: &mut Vec<Finding>,
    workers: Option<usize>,
) -> Result<(), CodecError> {
    pcurve_image_comparisons(
        ctx,
        index,
        evaluations,
        &BTreeMap::new(),
        workers.unwrap_or_else(cadmpeg_core::parallelism),
        |comparison| {
            if !comparison.agrees {
                let mismatch = comparison.mismatch;
                super::record_finding(
                    findings,
                    Check::GeometricConsistency,
                    Severity::Error,
                    Some(comparison.subject),
                    cadmpeg_ir::rule!(
                    "geometry_consistency.pcurve-mapped-through-face-surface-misses",
                    "pcurve mapped through the face surface misses the edge's vertex positions \
                     by {mismatch:.6}"
                ),
                );
            }
            if comparison.against_use {
                super::record_finding(
                    findings,
                    Check::GeometricConsistency,
                    Severity::Error,
                    Some(comparison.subject),
                    cadmpeg_ir::rule!(
                        "geometry_consistency.pcurve-interval-runs-against-coedge",
                        "the pcurve interval of the coedge runs from its end to its start"
                    ),
                );
            }
        },
    )
    .map_err(Into::into)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod parallel_tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::units::FinitePoint3;

    #[test]
    fn ordered_geometry_checks_preserve_partial_findings_and_work_caps() {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let p = ir.geometry.points[0].position().get();
        ir.geometry.points[0]
            .set_position(FinitePoint3::new(Point3::new(p.x, p.y, p.z + 1.0)).unwrap());
        let edges = ir.geometry.edges.clone();
        for _ in 0..24 {
            ir.geometry.edges.extend_from_slice(&edges);
        }
        let id: cadmpeg_ir::ids::PcurveId = "test:model:pcurve#sample".try_into().unwrap();
        ir.geometry
            .pcurves
            .push(cadmpeg_ir::geometry::pcurve::Pcurve {
                id: id.clone(),
                geometry: PcurveGeometry::Nurbs {
                    nurbs: cadmpeg_ir::test_support::nurbs::pcurve(),
                },
                metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
            });
        let mut coedge = ir.geometry.coedges[0].clone();
        coedge.pcurves.push(cadmpeg_ir::topology::PcurveUse {
            pcurve: id,
            isoparametric: None,
            parameter_range: None,
        });
        ir.geometry.coedges = vec![coedge; 260];
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let run = |workers, depth| {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::default();
            policy.limits.max_recursion_depth = depth;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let mut findings = Vec::new();
            let endpoints = check_endpoints_on(&ctx, &index, &mut findings, workers);
            let pass = ModelEvaluationPass::new();
            let mut images = Vec::new();
            let result =
                pcurve_image_comparisons(&ctx, &index, &pass, &BTreeMap::new(), workers, |v| {
                    images.push((v.subject, v.mismatch.to_bits(), v.agrees));
                });
            pass.report(&mut findings);
            (
                endpoints.is_ok(),
                result,
                ctx.resource_refusal(),
                findings,
                images,
            )
        };
        for depth in [0, 1, 256] {
            let serial = run(1, depth);
            assert_eq!(serial, run(4, depth));
            if depth == 0 {
                assert!(serial.2.is_some());
            }
            if depth == 256 {
                assert!(!serial.3.is_empty() && !serial.4.is_empty());
            }
        }
        cadmpeg_ir::test_support::evaluation_work::with_evaluation_cap(0, || {
            let serial = run(1, 256);
            assert!(serial
                .3
                .iter()
                .any(|finding| finding.severity == Severity::Warning));
            assert_eq!(serial, run(4, 256));
        });
    }
}
