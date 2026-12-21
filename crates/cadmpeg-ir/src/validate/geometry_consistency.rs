// SPDX-License-Identifier: Apache-2.0
//! Geometric consistency checks: evaluated carrier geometry must land on the
//! topology it supports.

use std::collections::BTreeMap;

use crate::document::CadIr;
use crate::eval::admission::{EvaluationAdmission, ModelEvaluationPass};
use crate::eval::curve_parameter_near_point;
use crate::eval::model_curve_point_by_id;
use crate::eval::model_surface_partials_by_id;
use crate::eval::model_surface_point_by_id;
use crate::eval::nurbs_pcurve_parameter_domain;
use crate::eval::pcurve_tangent;
use crate::eval::EvaluationFailure;
use crate::geometry::{
    pcurve::PcurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use crate::math::{Point3, Vector3};
use crate::report::{
    check::{Check, Finding},
    Severity,
};
use crate::scalar::{ExtendedReal, FiniteReal};
use crate::topology::{ParameterInterval, Sense};
use crate::units::{FinitePoint3, FiniteVector3};

use crate::geometry::legacy_cache::FitTolerance;
use crate::units::{
    binding_allowance, coincidence_allowance, tolerance_in_force, COINCIDENCE_TOLERANCE,
};
use cadmpeg_core::decode::{DecodeContext, ResourceLimit, WorkBudget};
use cadmpeg_core::CodecError;

use crate::index::identities::BorrowedIdentities;
use crate::index::StandardIndex;

/// A curve point as the checks measure it: the finite point, or the point an
/// evaluation outside the finite range reached, whose mismatch is then the
/// finding's measure. An evaluation with no value has no point.
fn measured_point(
    evaluation: Result<FinitePoint3, EvaluationFailure<Point3>>,
) -> Result<Option<Point3>, ResourceLimit> {
    match evaluation {
        Ok(point) => Ok(Some(point.get())),
        Err(failure) => failure.non_finite(),
    }
}

/// Model evaluations of one validation pass against its model index.
#[derive(Clone, Copy)]
struct PassEvaluator<'pass, 'model, P = &'pass ModelEvaluationPass> {
    index: &'pass crate::index::ModelIndex<'model>,
    pass: P,
}

trait EvaluationWork: Copy {
    fn evaluate<T>(
        self,
        admission: EvaluationAdmission<'_, '_>,
        run: impl for<'a> FnOnce(EvaluationAdmission<'a, 'a>) -> Result<T, EvaluationFailure<Point3>>,
    ) -> Result<T, EvaluationFailure<Point3>>;
}

impl EvaluationWork for &ModelEvaluationPass {
    fn evaluate<T>(
        self,
        admission: EvaluationAdmission<'_, '_>,
        run: impl for<'a> FnOnce(EvaluationAdmission<'a, 'a>) -> Result<T, EvaluationFailure<Point3>>,
    ) -> Result<T, EvaluationFailure<Point3>> {
        ModelEvaluationPass::evaluate(self, admission, run)
    }
}

impl EvaluationWork for &WorkBudget {
    fn evaluate<T>(
        self,
        admission: EvaluationAdmission<'_, '_>,
        run: impl for<'a> FnOnce(EvaluationAdmission<'a, 'a>) -> Result<T, EvaluationFailure<Point3>>,
    ) -> Result<T, EvaluationFailure<Point3>> {
        admission.within_work_slice(self, run)
    }
}

impl<P: EvaluationWork> PassEvaluator<'_, '_, P> {
    fn curve_point(
        self,
        ctx: &DecodeContext<'_>,
        curve: &crate::ids::CurveId,
        parameter: f64,
    ) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
        self.pass
            .evaluate(EvaluationAdmission::Decode(ctx), |admission| {
                model_curve_point_by_id(admission, self.index, curve, parameter)
            })
    }

    fn surface_point(
        self,
        ctx: &DecodeContext<'_>,
        surface: &crate::ids::SurfaceId,
        u: f64,
        v: f64,
    ) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
        self.pass
            .evaluate(EvaluationAdmission::Decode(ctx), |admission| {
                model_surface_point_by_id(admission, self.index, surface, u, v)
            })
    }

    fn surface_partials(
        self,
        ctx: &DecodeContext<'_>,
        surface: &crate::ids::SurfaceId,
        u: f64,
        v: f64,
    ) -> Result<crate::eval::SurfacePartials<FinitePoint3, FiniteVector3>, EvaluationFailure<Point3>>
    {
        self.pass
            .evaluate(EvaluationAdmission::Decode(ctx), |admission| {
                model_surface_partials_by_id(admission, self.index, surface, u, v)
            })
    }
}

/// The worse of two endpoint mismatches. A mismatch that is NaN states no
/// comparison, and is the measure: `f64::max` would drop it.
fn worse_mismatch(first: f64, second: f64) -> f64 {
    if first.is_nan() || second.is_nan() {
        f64::NAN
    } else {
        first.max(second)
    }
}

/// The bound a decoder applies to a procedural support side: two
/// independently evaluated procedural carriers can each consume the binding
/// allowance, which the solved cache's explicit fit tolerance widens when it
/// is larger.
fn procedural_support_allowance(
    document_tolerance: crate::scalar::PositiveLength,
    cache_fit_tolerance: Option<f64>,
) -> f64 {
    COINCIDENCE_TOLERANCE + binding_allowance(document_tolerance, &[cache_fit_tolerance])
}

/// The largest finite coordinate magnitude of `points`: the part of the
/// magnitude that enters a comparison's evaluation that the compared
/// positions give.
fn magnitude(points: &[Point3]) -> f64 {
    points
        .iter()
        .flat_map(|point| [point.x, point.y, point.z])
        .filter(|coordinate| coordinate.is_finite())
        .fold(0.0, |largest, coordinate| largest.max(coordinate.abs()))
}

/// The fit tolerance of the solved cache that a surface is evaluated
/// through, where it states one.
fn surface_cache_fit(index: &crate::index::ModelIndex<'_>, surface: &str) -> Option<f64> {
    index
        .procedural_surface_for_surface(surface, crate::index::StandardIndex)
        .and_then(crate::geometry::ProceduralSurface::cache_fit_tolerance)
        .or_else(|| {
            index
                .surfaces(surface, crate::index::StandardIndex)
                .and_then(|surface| surface.geometry.solved())
                .and_then(|surface| match surface {
                    crate::geometry::SolvedSurfaceGeometry::Nurbs(surface) => {
                        surface.cache_fit_tolerance()
                    }
                    _ => None,
                })
        })
        .map(FitTolerance::get)
}

/// A surface curve states its fit tolerance as a scalar or as an ASM
/// cache-first tail. Both at once are two homes for one fact.
pub(super) fn check_surface_curve_fit_home(ir: &CadIr, findings: &mut Vec<Finding>) {
    for procedural in &ir.geometry.procedural_curves {
        let crate::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceCurve {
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
            crate::rule!(
                "geometry_consistency.surface-curve-states-fit-tolerance-and-cache-first-tail",
                "a surface curve states a fit tolerance and a cache-first tail"
            ),
        );
    }
}

/// Embedded support pcurves must map through their surfaces onto the curve
/// they constrain at both ends of the used parameter hull.
pub(super) fn check_procedural_support_consistency(
    ctx: &DecodeContext<'_>,
    index: &crate::index::ModelIndex<'_>,
    evaluations: &ModelEvaluationPass,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    check_procedural_support_consistency_on(
        ctx,
        index,
        evaluations,
        findings,
        cadmpeg_core::parallelism().min(4),
    )
}

fn check_procedural_support_consistency_on(
    ctx: &DecodeContext<'_>,
    index: &crate::index::ModelIndex<'_>,
    evaluations: &ModelEvaluationPass,
    findings: &mut Vec<Finding>,
    workers: usize,
) -> Result<(), CodecError> {
    const CHUNK: usize = 32;
    let ir = index.ir();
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
    let lookups = ProceduralLookups {
        curves,
        owners,
        curve_fits,
    };
    let items = &ir.geometry.procedural_curves;
    let mut done = 0;
    #[cfg(test)]
    let test_capped = crate::test_support::evaluation_work::EVALUATION_CAP
        .with(std::cell::Cell::get)
        .is_some();
    #[cfg(not(test))]
    let test_capped = false;
    if workers > 1 && !test_capped && !cfg!(target_arch = "wasm32") && items.len() > CHUNK {
        // Pre-initialize shared ModelIndex maps once so workers read lock-free.
        // discarded-value: warms lazy OnceLock map before forking workers.
        let _ = index.surfaces("", StandardIndex);
        // discarded-value: warms lazy OnceLock map before forking workers.
        let _ = index.curve_use_hull("");
        // discarded-value: warms lazy OnceLock map before forking workers.
        let _ = index.procedural_surface_for_surface("", StandardIndex);
        let shadow = ModelEvaluationPass::new();
        let charge = |pass: &ModelEvaluationPass, consumed| {
            pass.evaluate::<_, Point3>(EvaluationAdmission::Decode(ctx), |admission| {
                crate::index::IndexQuery::work(
                    &admission,
                    consumed,
                    "procedural support evaluations",
                )?;
                Ok(())
            })
        };
        let window_size = CHUNK.checked_mul(workers).unwrap_or(items.len());
        'windows: for window in items.chunks(window_size) {
            let chunks: Vec<_> = window.chunks(CHUNK).collect();
            let forks = ctx.fork_each(workers, &chunks, |local, chunk| {
                let work = WorkBudget::new(1 << 20);
                let model = PassEvaluator { index, pass: &work };
                let mut local_findings = Vec::new();
                for procedural in *chunk {
                    if check_procedural_support_item(
                        local,
                        index,
                        &lookups,
                        model,
                        procedural,
                        &mut local_findings,
                    )
                    .is_err()
                    {
                        return None;
                    }
                    if work.exhausted() {
                        return None;
                    }
                }
                (!work.exhausted()).then(|| (work.consumed(), local_findings))
            });
            let complete = forks.len() == chunks.len();
            for (chunk, fork) in chunks.iter().zip(forks) {
                let consumed = fork.value.0;
                if charge(&shadow, consumed).is_err() || !ctx.commit_fork(&fork) {
                    break 'windows;
                }
                if charge(evaluations, consumed).is_err() {
                    done += chunk.len();
                    findings.extend(fork.value.1);
                    break 'windows;
                }
                findings.extend(fork.value.1);
                done += chunk.len();
            }
            if !complete {
                break;
            }
        }
    }
    let model = PassEvaluator {
        index,
        pass: evaluations,
    };
    for procedural in &items[done..] {
        check_procedural_support_item(ctx, index, &lookups, model, procedural, findings)?;
    }
    Ok(())
}

struct ProceduralLookups<'a> {
    curves: BorrowedIdentities<'a, &'a crate::geometry::CurveGeometry>,
    owners: BorrowedIdentities<'a, &'a crate::ids::CurveId>,
    curve_fits: BorrowedIdentities<'a, Option<f64>>,
}

fn check_procedural_support_item<P: EvaluationWork>(
    ctx: &DecodeContext<'_>,
    index: &crate::index::ModelIndex<'_>,
    lookups: &ProceduralLookups<'_>,
    model: PassEvaluator<'_, '_, P>,
    procedural: &crate::geometry::ProceduralCurve,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let curves = &lookups.curves;
    let owners = &lookups.owners;
    let curve_fits = &lookups.curve_fits;
    let ir = index.ir();
    let Some(owner) = owners.get_unique(procedural.id.as_str()).copied() else {
        return Ok(());
    };
    let solved_fit = procedural.cache_fit_tolerance().map(FitTolerance::get);
    if let crate::geometry::procedural_curves::ProceduralCurveDefinition::TolerantIntersection {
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
        // The pass reports an evaluation its work cap skipped.
        if evaluated
            .iter()
            .any(|evaluation| matches!(evaluation, Err(EvaluationFailure::WorkExhausted)))
        {
            return Ok(());
        }
        let [start, end] = evaluated.map(measured_point);
        let [Some(start), Some(end)] = [start?, end?] else {
            super::record_finding(
                findings,
                Check::GeometricConsistency,
                Severity::Warning,
                Some(procedural.id.as_str()),
                crate::rule!(
                    "geometry_consistency.charted-tolerant-intersection-does-not-evaluate",
                    "charted tolerant intersection does not evaluate at both endpoints"
                ),
            );
            return Ok(());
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
                crate::rule!(
                    "geometry_consistency.charted-tolerant-intersection-misses-endpoint-witnesses",
                    "charted tolerant intersection misses its endpoint witnesses by \
                     {mismatch:.6}"
                ),
            );
        }
        return Ok(());
    }
    if let crate::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceOffset(
        definition_payload,
    ) = procedural.definition()
    {
        let context = definition_payload.context();
        let base = definition_payload.base();
        let base_endpoints = definition_payload.base_endpoints();
        let offset = definition_payload.distance().get();
        let Some(solved_curve) = curves.get(owner.as_str()) else {
            return Ok(());
        };
        let (solved_parameters, parameters) =
            support_contract_parameters(index, owner.as_str(), context);
        let solved = solved_parameters.map(|parameter| {
            measured_point(crate::eval::decode::curve_point(
                ctx,
                solved_curve,
                parameter,
            ))
        });
        let [Some(solved_start), Some(solved_end)] = [solved[0]?, solved[1]?] else {
            return Ok(());
        };
        let witness = construction_witness(context, parameters, |parameter| {
            measured_point(crate::eval::decode::curve_point(
                ctx,
                solved_curve,
                parameter,
            ))
        })?;
        let base_fit = curve_fits.get(base.as_str()).copied().flatten();
        let Some(base) = curves.get(base.as_str()) else {
            return Ok(());
        };
        let base = base_endpoints.map(|parameter| match parameter {
            Some(parameter) => {
                measured_point(crate::eval::decode::curve_point(ctx, base, parameter.get()))
            }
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
            return Ok(());
        };
        let construction = context.parameter_range().endpoints();
        let [witness_start, witness_end] = if parameters == construction {
            [solved_start, solved_end]
        } else {
            let witnesses = construction.map(|parameter| {
                measured_point(crate::eval::decode::curve_point(
                    ctx,
                    solved_curve,
                    parameter,
                ))
            });
            let [Some(start), Some(end)] = [witnesses[0]?, witnesses[1]?] else {
                return Ok(());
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
                crate::rule!(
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
        return Ok(());
    }
    let (context, third) = match procedural.definition() {
        crate::geometry::procedural_curves::ProceduralCurveDefinition::Law { context, .. } => {
            (std::borrow::Cow::Borrowed(context), None)
        }
        crate::geometry::procedural_curves::ProceduralCurveDefinition::Intersection {
            context,
            ..
        } => (std::borrow::Cow::Borrowed(context), None),
        crate::geometry::procedural_curves::ProceduralCurveDefinition::Silhouette(
            definition_payload,
        ) => (
            std::borrow::Cow::Borrowed(definition_payload.context()),
            None,
        ),
        crate::geometry::procedural_curves::ProceduralCurveDefinition::Projection(
            definition_payload,
        ) => {
            let context = definition_payload.context();

            (std::borrow::Cow::Borrowed(context), None)
        }
        crate::geometry::procedural_curves::ProceduralCurveDefinition::TwoSidedOffset(
            definition_payload,
        ) => {
            let context = definition_payload.context();
            (std::borrow::Cow::Borrowed(context), None)
        }
        crate::geometry::procedural_curves::ProceduralCurveDefinition::SurfaceCurve {
            family,
            ..
        } => (std::borrow::Cow::Borrowed(family.context()), None),
        crate::geometry::procedural_curves::ProceduralCurveDefinition::Spring(
            definition_payload,
        ) => (
            std::borrow::Cow::Borrowed(definition_payload.support_context()),
            None,
        ),
        crate::geometry::procedural_curves::ProceduralCurveDefinition::ThreeSurfaceIntersection(
            definition_payload,
        ) => {
            let context = definition_payload.context();
            let third = definition_payload.third();
            (std::borrow::Cow::Borrowed(context), Some(third))
        }
        _ => return Ok(()),
    };
    let Some(curve) = curves.get(owner.as_str()) else {
        return Ok(());
    };
    let (solved_parameters, parameters) =
        support_contract_parameters(index, owner.as_str(), &context);
    let solved = solved_parameters
        .map(|parameter| measured_point(crate::eval::decode::curve_point(ctx, curve, parameter)));
    let [Some(solved_start), Some(solved_end)] = [solved[0]?, solved[1]?] else {
        return Ok(());
    };
    let witness = construction_witness(&context, parameters, |parameter| {
        measured_point(crate::eval::decode::curve_point(ctx, curve, parameter))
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
    Ok(())
}

/// The distance within which a support side meets its endpoint contract.
#[derive(Clone, Copy)]
struct SideAllowance {
    /// The decoder's bound: the binding allowance of the solved cache,
    /// widened per side by the support surface's.
    binding: f64,
    /// Where validation compares, the fit tolerance of the cache that the
    /// contract's endpoints and the construction witness are each evaluated
    /// through. Validation takes the larger of part 10's coincidence
    /// allowance and the decoder's bound.
    fits: Option<[Option<f64>; 2]>,
}

impl SideAllowance {
    fn validation(
        linear: crate::scalar::PositiveLength,
        constrained: Option<f64>,
        witness: Option<f64>,
    ) -> Self {
        Self {
            binding: procedural_support_allowance(linear, witness),
            fits: Some([constrained, witness]),
        }
    }

    /// The bound for a side whose support surface's cache states
    /// `surface_fit`, comparing positions of `magnitude`; `witness` where the
    /// comparison takes the construction witness.
    fn bound(
        self,
        linear: crate::scalar::PositiveLength,
        surface_fit: Option<f64>,
        magnitude: f64,
        witness: bool,
    ) -> f64 {
        let binding = self
            .binding
            .max(procedural_support_allowance(linear, surface_fit));
        match self.fits {
            None => binding,
            Some([constrained, witness_fit]) => coincidence_allowance(
                linear.get(),
                &[if witness { witness_fit } else { constrained }, surface_fit],
                magnitude,
            )
            .max(binding),
        }
    }
}

#[derive(Clone, Copy)]
enum SupportEndpointContract {
    Coincident([Point3; 2]),
    Offset {
        endpoints: [Point3; 2],
        distance: f64,
    },
}

fn check_support_sides<P: EvaluationWork>(
    ctx: &DecodeContext<'_>,
    supports: (
        &crate::geometry::intersection_curves::IntcurveSupportContext,
        Option<&crate::geometry::intersection_curves::IntcurveSupportSide>,
        [f64; 2],
        Option<ConstructionWitness>,
    ),
    contract: SupportEndpointContract,
    model: PassEvaluator<'_, '_, P>,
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
                crate::rule!("geometry_consistency.procedural-support-side-misses-endpoint-distance", 
                "procedural support side {side_index} misses its endpoint distance contract by \
                 {mismatch:.6}"
            ),
            );
        },
    )
}

/// Return support-side indexes whose endpoint images miss a solved cache.
/// Uses the same parameter maps, evaluation admission and distance allowance
/// as the procedural support consistency check. Unevaluable sides are absent;
/// resource refusals propagate.
pub fn cache_support_endpoint_failures(
    ctx: &DecodeContext<'_>,
    index: &crate::index::ModelIndex<'_>,
    curve: &crate::geometry::Curve,
    context: &crate::geometry::intersection_curves::IntcurveSupportContext,
    cache_fit_tolerance: Option<f64>,
) -> Result<Vec<usize>, CodecError> {
    let (solved_parameters, parameters) =
        support_contract_parameters(index, curve.id.as_str(), context);
    let solved = solved_parameters.map(|parameter| {
        measured_point(crate::eval::decode::curve_point(
            ctx,
            &curve.geometry,
            parameter,
        ))
    });
    let [Some(start), Some(end)] = [solved[0]?, solved[1]?] else {
        return Ok(Vec::new());
    };
    let witness = construction_witness(context, parameters, |parameter| {
        measured_point(crate::eval::decode::curve_point(
            ctx,
            &curve.geometry,
            parameter,
        ))
    })?;
    let evaluations = ModelEvaluationPass::new();
    let mut sides = Vec::new();
    visit_support_failures(
        ctx,
        (context, None, parameters, witness),
        SupportEndpointContract::Coincident([start, end]),
        PassEvaluator {
            index,
            pass: &evaluations,
        },
        SideAllowance {
            binding: procedural_support_allowance(
                index.ir().tolerances.linear,
                cache_fit_tolerance,
            ),
            fits: None,
        },
        |side, _mismatch| sides.push(side),
    )?;
    Ok(sides)
}

fn visit_support_failures<P: EvaluationWork>(
    ctx: &DecodeContext<'_>,
    supports: (
        &crate::geometry::intersection_curves::IntcurveSupportContext,
        Option<&crate::geometry::intersection_curves::IntcurveSupportSide>,
        [f64; 2],
        Option<ConstructionWitness>,
    ),
    contract: SupportEndpointContract,
    model: PassEvaluator<'_, '_, P>,
    allowance: SideAllowance,
    mut failure: impl FnMut(usize, f64),
) -> Result<(), CodecError> {
    let (context, third, parameters, witness) = supports;
    let (constrained, expected_distance) = match contract {
        SupportEndpointContract::Coincident(endpoints) => (endpoints, None),
        SupportEndpointContract::Offset {
            endpoints,
            distance,
        } => (endpoints, Some(distance)),
    };
    for (side_index, side) in context.sides().iter().chain(third).enumerate() {
        let (Some(surface_id), Some(pcurve)) = (&side.surface, &side.pcurve) else {
            continue;
        };
        let surface_fit = surface_cache_fit(model.index, surface_id.as_str());
        let linear = model.index.ir().tolerances.linear;
        // A non-finite pcurve or support point is measured as a finite one
        // is: the mismatch it produces is the finding's measure. The bound
        // goes with the positions compared.
        let mismatch_at = |constrained: [Point3; 2],
                           parameters: [f64; 2],
                           witness: bool|
         -> Result<Option<(f64, f64)>, ResourceLimit> {
            let support = parameters.map(|parameter| -> Result<Option<Point3>, ResourceLimit> {
                let Some(parameter) = side.pcurve_parameter(context.parameter_range(), parameter)
                else {
                    return Ok(None);
                };
                let uv =
                    match crate::eval::decode::pcurve_uv(ctx, &pcurve.geometry, parameter.get()) {
                        Ok(uv) => uv.get(),
                        Err(failure) => {
                            let Some(uv) = failure.non_finite()? else {
                                return Ok(None);
                            };
                            uv
                        }
                    };
                match model.surface_point(ctx, surface_id, uv.u, uv.v) {
                    Ok(point) => Ok(Some(point.get())),
                    Err(failure) => failure.non_finite(),
                }
            });
            let [Some(support_start), Some(support_end)] = [support[0]?, support[1]?] else {
                return Ok(None);
            };
            let endpoint_mismatch = |constrained, support| {
                let distance = Point3::distance(constrained, support);
                expected_distance.map_or(distance, |expected| (distance - expected).abs())
            };
            let mismatch = worse_mismatch(
                endpoint_mismatch(constrained[0], support_start),
                endpoint_mismatch(constrained[1], support_end),
            );
            let positions = [constrained[0], constrained[1], support_start, support_end];
            Ok(Some((
                mismatch,
                allowance.bound(linear, surface_fit, magnitude(&positions), witness),
            )))
        };
        let Some((mismatch, bound)) = mismatch_at(constrained, parameters, false)? else {
            continue;
        };
        let meets = |(mismatch, bound): (f64, f64)| mismatch.is_finite() && mismatch <= bound;
        if meets((mismatch, bound)) {
            continue;
        }
        // A symmetric interval holds both signs of a hull, so the range
        // does not show whether the curve is reversed.
        let negated = parameters.map(|parameter| -parameter);
        if on_construction(context, negated)
            && mismatch_at(constrained, negated, false)?.is_some_and(meets)
        {
            continue;
        }
        if let Some((endpoints, construction)) = witness {
            if mismatch_at(endpoints, construction, true)?.is_some_and(meets) {
                continue;
            }
        }
        failure(side_index, mismatch);
    }
    Ok(())
}

/// The construction endpoints as solved points and as construction parameters.
type ConstructionWitness = ([Point3; 2], [f64; 2]);

/// The construction endpoints as a second witness of a used-hull contract: a
/// support pcurve that meets the curve at the construction ends satisfies the
/// contract even when its fit leaves an interior hull end outside the allowance.
fn construction_witness(
    context: &crate::geometry::intersection_curves::IntcurveSupportContext,
    parameters: [f64; 2],
    mut point: impl FnMut(f64) -> Result<Option<Point3>, ResourceLimit>,
) -> Result<Option<ConstructionWitness>, ResourceLimit> {
    let construction = context.parameter_range().endpoints();
    if parameters == construction {
        return Ok(None);
    }
    let (Some(start), Some(end)) = (point(construction[0])?, point(construction[1])?) else {
        return Ok(None);
    };
    Ok(Some(([start, end], construction)))
}

/// Relative slack for a used parameter lying on the construction interval.
const EPS_USE_IN_CONSTRUCTION: f64 = 1.0e-9;

/// The endpoints of a support contract as solved-curve parameters and as
/// construction parameters. Edge and coedge ranges are on the solved curve. A
/// reversed curve is the negation of its construction parameter, so its use
/// hull lies on the negated construction interval. A hull on neither interval
/// leaves the full construction interval.
fn support_contract_parameters(
    index: &crate::index::ModelIndex<'_>,
    owner: &str,
    context: &crate::geometry::intersection_curves::IntcurveSupportContext,
) -> ([f64; 2], [f64; 2]) {
    let construction = context.parameter_range().endpoints();
    let Some(hull) = index.curve_use_hull(owner) else {
        return (construction, construction);
    };
    if on_construction(context, hull) {
        return (hull, hull);
    }
    let negated = hull.map(|parameter| -parameter);
    if on_construction(context, negated) {
        return (hull, negated);
    }
    (construction, construction)
}

fn on_construction(
    context: &crate::geometry::intersection_curves::IntcurveSupportContext,
    range: [f64; 2],
) -> bool {
    let [start, end] = context.parameter_range().endpoints();
    let (low, high) = (start.min(end), start.max(end));
    let slack = EPS_USE_IN_CONSTRUCTION * (high - low).max(1.0);
    range
        .iter()
        .all(|parameter| (low - slack..=high + slack).contains(parameter))
}

fn curve_owners(ir: &CadIr) -> BorrowedIdentities<'_, &crate::ids::CurveId> {
    BorrowedIdentities::build(|add| {
        for curve in &ir.geometry.curves {
            if let Some(construction) = curve.geometry.procedural_construction() {
                add(construction.as_str(), &curve.id);
            }
        }
    })
}

/// Whether a curve carrier is open: a bounded carrier whose ends do not
/// coincide within `bound`, or an unbounded line, parabola, or hyperbola. A
/// carrier that neither its kind nor an evaluation decides is not open.
fn carrier_is_open(
    ctx: &DecodeContext<'_>,
    geometry: &crate::geometry::CurveGeometry,
    domain: Option<[f64; 2]>,
    bound: impl Fn([Point3; 2]) -> f64,
) -> Result<bool, CodecError> {
    if let Some([start_t, end_t]) = domain {
        let (Some(at_start), Some(at_end)) = (
            measured_point(crate::eval::decode::curve_point(ctx, geometry, start_t))?,
            measured_point(crate::eval::decode::curve_point(ctx, geometry, end_t))?,
        ) else {
            return Ok(false);
        };
        return Ok(!crate::eval::curve_endpoints_coincident(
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

/// Whether `edge`, which has no vertex, lies on an open carrier: it states no
/// parameter range and `curve` is open within the edge's allowance, which
/// the fit tolerance of the curve's procedural cache widens.
pub(super) fn vertexless_edge_on_open_carrier(
    ctx: &DecodeContext<'_>,
    linear: crate::scalar::PositiveLength,
    edge: &crate::topology::Edge,
    curve: &crate::geometry::Curve,
    cache_fit_tolerance: Option<crate::geometry::legacy_cache::FitTolerance>,
) -> Result<bool, CodecError> {
    if edge.param_range().is_some() {
        return Ok(false);
    }
    let in_force = tolerance_in_force(
        linear,
        &[edge.tolerance.map(crate::scalar::PositiveLength::get)],
    );
    let fit = cache_fit_tolerance.map(FitTolerance::get);
    let binding = binding_allowance(
        linear,
        &[edge.tolerance.map(crate::scalar::PositiveLength::get), fit],
    );
    carrier_is_open(
        ctx,
        &curve.geometry,
        crate::eval::bounded_curve_domain(curve),
        |ends| coincidence_allowance(in_force, &[fit], magnitude(&ends)).max(binding),
    )
}

/// A vertex at one end of a comparison: its distance from the position part
/// 10 compares it with, and the allowance there.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ComparedEnd<'ir> {
    pub(crate) vertex: &'ir str,
    pub(crate) distance: f64,
    pub(crate) allowance: f64,
}

/// The carrier a comparison evaluates its positions on.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ComparedCarrier<'ir> {
    Curve(&'ir crate::geometry::Curve),
    Surface(&'ir SurfaceGeometry),
}

/// One comparison of part 10 between the two vertices of an edge and the
/// positions a carrier gives them: an edge's curve ends, a coedge's use-curve
/// ends, or a coedge's pcurve image on its face's surface.
#[derive(Debug)]
pub(crate) struct VertexComparison<'ir> {
    /// The edge or coedge the comparison is made for.
    pub(crate) subject: &'ir str,
    /// The records the compared positions are evaluated from.
    pub(crate) records: ComparedRecords<'ir>,
    pub(crate) carrier: ComparedCarrier<'ir>,
    pub(crate) ends: [ComparedEnd<'ir>; 2],
    /// Whether the positions agree with the vertices within the allowances.
    pub(crate) agrees: bool,
    /// The measure a finding states where the positions disagree.
    pub(crate) mismatch: f64,
}

/// The records a comparison's positions are evaluated from: the pcurves of
/// its coedge's uses, then the others in order.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ComparedRecords<'ir> {
    pcurves: &'ir [crate::topology::PcurveUse],
    others: [Option<&'ir str>; 4],
}

impl<'ir> ComparedRecords<'ir> {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &'ir str> + '_ {
        self.pcurves
            .iter()
            .map(|pcurve| pcurve.pcurve.as_str())
            .chain(self.others.iter().flatten().copied())
    }
}

/// The two ends of a curve evaluated against two vertices.
struct MeasuredEnds {
    at: [Point3; 2],
    vertices: [Point3; 2],
    bound: f64,
}

/// Run bounded batches and deliver only the prefix whose charges commit.
/// A refused chunk and the remaining suffix run on the caller's context.
pub(crate) fn compared_chunks<'a, I: Sync, T: Send, E>(
    ctx: &DecodeContext<'_>,
    workers: usize,
    items: &'a [I],
    chunk_size: usize,
    run: impl Fn(&DecodeContext<'_>, &'a [I], &mut Vec<T>) -> Result<(), E> + Sync,
    mut consume: impl FnMut(Vec<T>),
) -> Result<(), E> {
    let mut done = 0;
    if workers > 1 && !cfg!(target_arch = "wasm32") && items.len() > chunk_size {
        let window_size = chunk_size
            .checked_mul(workers)
            .and_then(|n| n.checked_mul(2))
            .unwrap_or(items.len());
        for window in items.chunks(window_size) {
            let chunks: Vec<_> = window.chunks(chunk_size).collect();
            let prefix = ctx.fork_prefix(workers, &chunks, |local, chunk| {
                let mut values = Vec::new();
                run(local, chunk, &mut values).ok()?;
                Some(values)
            });
            let complete = prefix.len() == chunks.len();
            for (chunk, values) in chunks.iter().zip(prefix) {
                done += chunk.len();
                consume(values);
            }
            if !complete {
                break;
            }
        }
    }
    for chunk in items[done..].chunks(chunk_size) {
        let mut values = Vec::new();
        let result = run(ctx, chunk, &mut values);
        consume(values);
        result?;
    }
    Ok(())
}

/// The lookups the curve-end comparisons of one document read.
pub(crate) struct CurveEndComparisons<'index, 'ir> {
    index: &'index crate::index::ModelIndex<'ir>,
    widened: &'index BTreeMap<String, f64>,
    domains: BorrowedIdentities<'ir, [f64; 2]>,
    fits: BorrowedIdentities<'ir, Option<FitTolerance>>,
}

impl<'index, 'ir> CurveEndComparisons<'index, 'ir> {
    pub(crate) fn new(
        index: &'index crate::index::ModelIndex<'ir>,
        widened: &'index BTreeMap<String, f64>,
    ) -> Self {
        let ir = index.ir();
        let owners = curve_owners(ir);
        Self {
            index,
            widened,
            domains: BorrowedIdentities::build(|add| {
                for curve in &ir.geometry.curves {
                    if let Some(domain) = crate::eval::bounded_curve_domain(curve) {
                        add(curve.id.as_str(), domain);
                    }
                }
            }),
            fits: BorrowedIdentities::build(|add| {
                for curve in &ir.geometry.procedural_curves {
                    if let Some(owner) = owners.get_unique(curve.id.as_str()) {
                        add(owner.as_str(), curve.cache_fit_tolerance());
                    }
                }
            }),
        }
    }

    fn curve(&self, id: &crate::ids::CurveId) -> Option<&'ir crate::geometry::Curve> {
        self.index.curves(id.as_str(), StandardIndex)
    }

    fn fit(&self, curve: &crate::geometry::Curve) -> Option<FitTolerance> {
        self.fits.get(curve.id.as_str()).copied().flatten()
    }

    /// `curve` at `parameters` against the positions of `vertices`, with the
    /// allowance of part 10 for an end of `edge`.
    fn measure(
        &self,
        ctx: &DecodeContext<'_>,
        edge: &crate::topology::Edge,
        curve: &crate::geometry::Curve,
        vertices: [&str; 2],
        [start_t, end_t]: [f64; 2],
    ) -> Result<Option<MeasuredEnds>, ResourceLimit> {
        let (Some((start, start_tol)), Some((end, end_tol))) = (
            self.index.vertex_position(vertices[0]),
            self.index.vertex_position(vertices[1]),
        ) else {
            return Ok(None);
        };
        let (Some(at_start), Some(at_end)) = (
            measured_point(crate::eval::decode::curve_point(
                ctx,
                &curve.geometry,
                start_t,
            ))?,
            measured_point(crate::eval::decode::curve_point(
                ctx,
                &curve.geometry,
                end_t,
            ))?,
        ) else {
            return Ok(None);
        };
        let tolerances = [
            edge.tolerance.map(crate::scalar::PositiveLength::get),
            self.widened.get(vertices[0]).copied().or(*start_tol),
            self.widened.get(vertices[1]).copied().or(*end_tol),
        ];
        let fit = self.fit(curve).map(FitTolerance::get);
        let bound = coincidence_allowance(
            tolerance_in_force(self.index.ir().tolerances.linear, &tolerances),
            &[fit],
            magnitude(&[at_start, at_end, *start, *end]),
        )
        .max(binding_allowance(
            self.index.ir().tolerances.linear,
            &[tolerances[0], tolerances[1], tolerances[2], fit],
        ));
        Ok(Some(MeasuredEnds {
            at: [at_start, at_end],
            vertices: [*start, *end],
            bound,
        }))
    }

    fn comparison(
        subject: &'ir str,
        curve: &'ir crate::geometry::Curve,
        edge: Option<&'ir str>,
        vertices: [&'ir str; 2],
        measured: &MeasuredEnds,
    ) -> VertexComparison<'ir> {
        let records = ComparedRecords {
            pcurves: &[],
            others: [
                edge,
                Some(curve.id.as_str()),
                curve
                    .geometry
                    .procedural_construction()
                    .map(crate::ids::ProceduralCurveId::as_str),
                None,
            ],
        };
        let distances = [
            Point3::distance(measured.at[0], measured.vertices[0]),
            Point3::distance(measured.at[1], measured.vertices[1]),
        ];
        let mismatch = worse_mismatch(distances[0], distances[1]);
        let end = |index: usize| ComparedEnd {
            vertex: vertices[index],
            distance: distances[index],
            allowance: measured.bound,
        };
        VertexComparison {
            subject,
            records,
            carrier: ComparedCarrier::Curve(curve),
            ends: [end(0), end(1)],
            agrees: mismatch.is_finite() && mismatch <= measured.bound,
            mismatch,
        }
    }

    /// The ends of a ranged edge's curve against the edge's vertices.
    pub(crate) fn edge(
        &self,
        ctx: &DecodeContext<'_>,
        edge: &'ir crate::topology::Edge,
    ) -> Result<Option<VertexComparison<'ir>>, ResourceLimit> {
        let (Some(curve), Some(ends), Some(range)) = (
            edge.curve().and_then(|curve| self.curve(curve)),
            &edge.ends,
            edge.param_range(),
        ) else {
            return Ok(None);
        };
        let vertices = [ends.start.as_str(), ends.end.as_str()];
        let measured = self.measure(ctx, edge, curve, vertices, range.get())?;
        Ok(measured
            .map(|measured| Self::comparison(edge.id.as_str(), curve, None, vertices, &measured)))
    }

    /// The ends of a coedge's use curve against the vertices it traverses.
    pub(crate) fn coedge(
        &self,
        ctx: &DecodeContext<'_>,
        coedge: &'ir crate::topology::Coedge,
    ) -> Result<Option<VertexComparison<'ir>>, ResourceLimit> {
        let Some(use_curve) = &coedge.use_curve else {
            return Ok(None);
        };
        let (Some(curve), Some(edge)) = (
            self.curve(&use_curve.curve),
            self.index.edges(coedge.edge.as_str(), StandardIndex),
        ) else {
            return Ok(None);
        };
        let Some(ends) = &edge.ends else {
            return Ok(None);
        };
        let vertices = match coedge.sense {
            Sense::Forward => [ends.start.as_str(), ends.end.as_str()],
            Sense::Reversed => [ends.end.as_str(), ends.start.as_str()],
        };
        let measured = self.measure(
            ctx,
            edge,
            curve,
            vertices,
            use_curve.parameter_range.endpoints(),
        )?;
        Ok(measured.map(|measured| {
            Self::comparison(
                coedge.id.as_str(),
                curve,
                Some(edge.id.as_str()),
                vertices,
                &measured,
            )
        }))
    }
}

/// An edge's curve evaluated at its parameter range must land on the edge's
/// start and end vertex positions within the topology tolerances or the
/// evaluated curve cache's fit tolerance. An edge with no range on an open
/// bounded curve must not have its start vertex at the curve's end and its end
/// vertex at the curve's start.
pub(super) fn check_edge_endpoint_consistency(
    ctx: &DecodeContext<'_>,
    index: &crate::index::ModelIndex<'_>,
    findings: &mut Vec<Finding>,
    workers: Option<usize>,
) -> Result<(), CodecError> {
    check_endpoints_on(
        ctx,
        index,
        findings,
        workers.unwrap_or_else(|| cadmpeg_core::parallelism().min(4)),
    )
}

fn check_endpoints_on(
    ctx: &DecodeContext<'_>,
    index: &crate::index::ModelIndex<'_>,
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
    edges: &'ir [crate::topology::Edge],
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
                    crate::rule!(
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
                        crate::rule!(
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
        let mismatch = worse_mismatch(
            Point3::distance(at_start, start),
            Point3::distance(at_end, end),
        );
        let reversed_mismatch = worse_mismatch(
            Point3::distance(at_start, end),
            Point3::distance(at_end, start),
        );
        let open = !crate::eval::curve_endpoints_coincident([at_start, at_end], bound);
        let along = mismatch <= bound;
        if open && reversed_mismatch <= bound && !along {
            super::record_finding(
                findings,
                Check::GeometricConsistency,
                Severity::Error,
                Some(edge.id.as_str()),
                crate::rule!("geometry_consistency.edge-runs-against-curve-start-vertex",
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
    coedges: &'ir [crate::topology::Coedge],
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
                crate::rule!(
                    "geometry_consistency.coedge-use-curve-endpoints-miss-traversal",
                    "coedge use-curve endpoints miss the traversal vertices by {mismatch:.6}"
                ),
            );
        }
    }
    Ok(())
}

/// A coedge's pcurve, mapped through its face's surface, must land on the
/// owning edge's vertex positions over the edge's parameter interval within
/// the topology tolerances or the evaluated pcurve carriers' fit tolerances.
/// Pcurve parameter sign and direction are independent of edge sense, so
/// either sign and either endpoint assignment satisfy the check.
pub(super) fn check_pcurve_surface_consistency(
    ctx: &DecodeContext<'_>,
    index: &crate::index::ModelIndex<'_>,
    evaluations: &ModelEvaluationPass,
    findings: &mut Vec<Finding>,
    workers: Option<usize>,
) -> Result<(), CodecError> {
    pcurve_image_comparisons(
        ctx,
        index,
        evaluations,
        &BTreeMap::new(),
        workers.unwrap_or_else(|| cadmpeg_core::parallelism().min(4)),
        |comparison| {
            if !comparison.agrees {
                let mismatch = comparison.mismatch;
                super::record_finding(
                    findings,
                    Check::GeometricConsistency,
                    Severity::Error,
                    Some(comparison.subject),
                    crate::rule!(
                    "geometry_consistency.pcurve-mapped-through-face-surface-misses",
                    "pcurve mapped through the face surface misses the edge's vertex positions \
                     by {mismatch:.6}"
                ),
                );
            }
        },
    )
    .map_err(Into::into)
}

/// The comparison of each coedge's pcurve image on its face's surface with
/// the owning edge's vertices, passed to `visit`. Where a candidate interval
/// agrees, its ends are the comparison's; otherwise the ends of the candidate
/// that misses least.
pub(crate) fn pcurve_image_comparisons<'ir>(
    ctx: &DecodeContext<'_>,
    index: &crate::index::ModelIndex<'ir>,
    evaluations: &ModelEvaluationPass,
    widened: &BTreeMap<String, f64>,
    workers: usize,
    mut visit: impl FnMut(VertexComparison<'ir>),
) -> Result<(), ResourceLimit> {
    const CHUNK: usize = 128;
    let ir = index.ir();
    let surface_owners = BorrowedIdentities::build(|add| {
        for surface in &ir.geometry.surfaces {
            if let Some(construction) = surface.geometry.procedural_construction() {
                add(construction.as_str(), &surface.id);
            }
        }
    });
    let procedurally_parameterized_surfaces = BorrowedIdentities::build(|add| {
        for surface in &ir.geometry.procedural_surfaces {
            if !matches!(
                surface.definition(),
                crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Subset(_)
            ) {
                if let Some(owner) = surface_owners.get_unique(surface.id.as_str()) {
                    add(owner.as_str(), ());
                }
            }
        }
    });
    let coedges = &ir.geometry.coedges;
    let mut done = 0;
    if workers > 1 && !cfg!(target_arch = "wasm32") && coedges.len() > CHUNK {
        // Both callers start a fresh shared pass here. Try each chunk's total
        // against a second pass first. If it fits one evaluation, each of
        // its evaluations also fits, including the last slice of the pass.
        let shadow = ModelEvaluationPass::new();
        let charge = |pass: &ModelEvaluationPass, consumed| {
            pass.evaluate::<_, Point3>(EvaluationAdmission::Decode(ctx), |admission| {
                crate::index::IndexQuery::work(&admission, consumed, "pcurve image evaluations")?;
                Ok(())
            })
        };
        let window_size = CHUNK.checked_mul(workers).unwrap_or(coedges.len());
        'windows: for window in coedges.chunks(window_size) {
            let chunks: Vec<_> = window.chunks(CHUNK).collect();
            let forks = ctx.fork_each(workers, &chunks, |local, chunk| {
                let work = WorkBudget::new(1 << 20);
                let mut found = Vec::new();
                compare_images(
                    local,
                    PassEvaluator { index, pass: &work },
                    &procedurally_parameterized_surfaces,
                    widened,
                    chunk,
                    &mut |v| found.push(v),
                )
                .ok()?;
                (!work.exhausted()).then(|| (work.consumed(), found))
            });
            let complete = forks.len() == chunks.len();
            for (chunk, fork) in chunks.iter().zip(forks) {
                let consumed = fork.value.0;
                if charge(&shadow, consumed).is_err() || !ctx.commit_fork(&fork) {
                    break 'windows;
                }
                assert!(
                    charge(evaluations, consumed).is_ok(),
                    "the fresh pass must admit the same prefix"
                );
                fork.value.1.into_iter().for_each(&mut visit);
                done += chunk.len();
            }
            if !complete {
                break;
            }
        }
    }
    compare_images(
        ctx,
        PassEvaluator {
            index,
            pass: evaluations,
        },
        &procedurally_parameterized_surfaces,
        widened,
        &coedges[done..],
        &mut visit,
    )
}

fn compare_images<'ir>(
    ctx: &DecodeContext<'_>,
    model: PassEvaluator<'_, 'ir, impl EvaluationWork>,
    procedurally_parameterized_surfaces: &BorrowedIdentities<'ir, ()>,
    widened: &BTreeMap<String, f64>,
    coedges: &'ir [crate::topology::Coedge],
    visit: &mut dyn FnMut(VertexComparison<'ir>),
) -> Result<(), ResourceLimit> {
    let index = model.index;
    let ir = index.ir();
    let vertices = |id: &str| {
        let (point, tolerance) = index.vertex_position(id)?;
        Some((point, widened.get(id).copied().or(*tolerance)))
    };
    for coedge in coedges {
        let Some((first_use, last_use)) = coedge.pcurves.first().zip(coedge.pcurves.last()) else {
            continue;
        };
        let (Some(first), Some(last)) = (
            index.pcurves(first_use.pcurve.as_str(), StandardIndex),
            index.pcurves(last_use.pcurve.as_str(), StandardIndex),
        ) else {
            continue;
        };
        let face = index
            .loops(coedge.owner_loop.as_str(), StandardIndex)
            .and_then(|lp| index.faces(lp.face.as_str(), StandardIndex));
        let Some(face) = face else {
            continue;
        };
        let Some(geometry) = index
            .surfaces(face.surface.as_str(), StandardIndex)
            .map(|surface| &surface.geometry)
        else {
            continue;
        };
        // A procedural construction defines its own UV space. Its solved
        // surface is a model-space cache, not the carrier of that UV
        // parameterization, so mapping the pcurve through the cache is not a
        // valid consistency test.
        if procedurally_parameterized_surfaces.contains(face.surface.as_str()) {
            continue;
        }
        let Some(edge) = index.edges(coedge.edge.as_str(), StandardIndex) else {
            continue;
        };
        let Some(ends) = &edge.ends else {
            continue;
        };
        let (Some((start, start_tol)), Some((end, end_tol))) =
            (vertices(ends.start.as_str()), vertices(ends.end.as_str()))
        else {
            continue;
        };
        // A single parameter-space image is checked over its candidate
        // intervals, honoring an opposite-sign parameterization and a stored
        // range. Multiple images are checked from the first image's start
        // extreme to the last image's end extreme.
        let curve_geometry = match edge.curve() {
            Some(curve) => index
                .curves(curve.as_str(), StandardIndex)
                .map(|curve| &curve.geometry),
            None => None,
        };
        let in_force = tolerance_in_force(
            ir.tolerances.linear,
            &[
                edge.tolerance.map(crate::scalar::PositiveLength::get),
                start_tol,
                end_tol,
                face.tolerance.map(crate::scalar::PositiveLength::get),
            ],
        );
        let surface_fit = surface_cache_fit(index, face.surface.as_str());
        // The image at the start is evaluated through the first pcurve and
        // the one at the end through the last.
        let image_fits = [
            first.fit_tolerance().map(FitTolerance::get),
            last.fit_tolerance().map(FitTolerance::get),
        ];
        let topology = [
            edge.tolerance.map(crate::scalar::PositiveLength::get),
            start_tol,
            end_tol,
            face.tolerance.map(crate::scalar::PositiveLength::get),
        ];
        let binding = binding_allowance(
            ir.tolerances.linear,
            &[
                topology[0],
                topology[1],
                topology[2],
                topology[3],
                image_fits[0],
                image_fits[1],
            ],
        );
        let compared =
            |image: Point3, (vertex, position): (&'ir str, Point3), end: usize| ComparedEnd {
                vertex,
                distance: Point3::distance(image, position),
                allowance: coincidence_allowance(
                    in_force,
                    &[image_fits[end], surface_fit],
                    magnitude(&[image, position]),
                )
                .max(binding),
            };
        // Recovering an occurrence interval is a topological operation. A
        // carrier fit tolerance may qualify the final image, but must not let
        // inverse recovery move an explicitly ranged occurrence onto a
        // different, merely nearby part of the carrier.
        let recovery_bound = binding_allowance(ir.tolerances.linear, &topology);
        // A malformed STEP export can retain a stale TRIMMED_CURVE interval
        // even though its carrier still reaches the edge vertices on another
        // interval. Check the declared interval, then recover a mapped
        // interval when the carrier needs another endpoint witness.
        let surface_context = SurfacePcurveContext {
            model,
            surface_id: &face.surface,
            geometry,
        };
        let declared = if coedge.pcurves.len() == 1 {
            pcurve_parameter_ranges(
                ctx,
                first,
                first_use
                    .parameter_range
                    .map(crate::geometry::procedural_curves::DirectedParameterRange::endpoints),
                edge.param_range().map(crate::units::FiniteVector::get),
            )?
        } else {
            let first_range = first_use
                .parameter_range
                .map(crate::geometry::procedural_curves::DirectedParameterRange::endpoints)
                .or(first.parameter_range().map(crate::units::FiniteVector::get));
            let first_range = match first_range {
                Some(range) => Some(range),
                None => pcurve_parameter_extremes(ctx, first)?,
            };
            let last_range = last_use
                .parameter_range
                .map(crate::geometry::procedural_curves::DirectedParameterRange::endpoints)
                .or(last.parameter_range().map(crate::units::FiniteVector::get));
            let last_range = match last_range {
                Some(range) => Some(range),
                None => pcurve_parameter_extremes(ctx, last)?,
            };
            match (first_range, last_range) {
                (Some([t0, _]), Some([_, t1])) => Some(vec![[t0, t1]]),
                _ => None,
            }
        };
        let start = (ends.start.as_str(), *start);
        let end = (ends.end.as_str(), *end);
        let mut minimum_mismatch: Option<f64> = None;
        let mut nearest: Option<[ComparedEnd<'ir>; 2]> = None;
        let mut qualified = false;
        let mut qualifies = |ranges: &Option<Vec<[f64; 2]>>| -> Result<bool, ResourceLimit> {
            for [t0, t1] in ranges.iter().flat_map(|ranges| ranges.iter()).copied() {
                // A non-finite pcurve or surface point is measured as a finite
                // one is: the distance it produces is the finding's measure.
                let pcurve_point = |geometry, parameter| match crate::eval::decode::pcurve_uv(
                    ctx, geometry, parameter,
                ) {
                    Ok(uv) => Ok(Some(uv.get())),
                    Err(failure) => failure.non_finite(),
                };
                let surface_point = |uv: crate::math::Point2| match model.surface_point(
                    ctx,
                    &face.surface,
                    uv.u,
                    uv.v,
                ) {
                    Ok(point) => Ok(Some(point.get())),
                    Err(failure) => failure.non_finite(),
                };
                let (Some(uv0), Some(uv1)) = (
                    pcurve_point(&first.geometry, t0)?,
                    pcurve_point(&last.geometry, t1)?,
                ) else {
                    continue;
                };
                let (Some(p0), Some(p1)) = (surface_point(uv0)?, surface_point(uv1)?) else {
                    continue;
                };
                let forward = [compared(p0, start, 0), compared(p1, end, 1)];
                let reversed = [compared(p0, end, 0), compared(p1, start, 1)];
                let [forward_mismatch, reversed_mismatch] = [forward, reversed]
                    .map(|ends| worse_mismatch(ends[0].distance, ends[1].distance));
                let mismatch = forward_mismatch.min(reversed_mismatch);
                let closer = if forward_mismatch.is_nan() || reversed_mismatch < forward_mismatch {
                    reversed
                } else {
                    forward
                };
                if minimum_mismatch.is_none_or(|minimum| {
                    minimum.is_nan() && !mismatch.is_nan() || mismatch < minimum
                }) {
                    nearest = Some(closer);
                }
                minimum_mismatch =
                    Some(minimum_mismatch.map_or(mismatch, |minimum| minimum.min(mismatch)));
                let agrees = |ends: &[ComparedEnd<'ir>; 2]| {
                    ends.iter()
                        .all(|end| end.distance.is_finite() && end.distance <= end.allowance)
                };
                if let Some(ends) = [forward, reversed].into_iter().find(agrees) {
                    nearest = Some(ends);
                    qualified = true;
                    return Ok(true);
                }
            }
            Ok(false)
        };
        // A forward-evaluated declared interval already proves consistency.
        // Recover another interval only when no declared candidate qualifies.
        if !qualifies(&declared)? {
            let recovered = edge_pcurve_parameter_ranges(
                ctx,
                &surface_context,
                curve_geometry,
                [start.1, end.1],
                first,
                last,
                recovery_bound,
            )?;
            qualifies(&recovered)?;
        }
        let (Some(mismatch), Some(ends)) = (minimum_mismatch, nearest) else {
            continue;
        };
        let records = ComparedRecords {
            pcurves: &coedge.pcurves,
            others: [
                Some(edge.id.as_str()),
                Some(face.id.as_str()),
                Some(face.surface.as_str()),
                geometry
                    .procedural_construction()
                    .map(crate::ids::ProceduralSurfaceId::as_str),
            ],
        };
        visit(VertexComparison {
            subject: coedge.id.as_str(),
            records,
            carrier: ComparedCarrier::Surface(geometry),
            ends,
            agrees: qualified,
            mismatch,
        });
    }
    Ok(())
}

/// Candidate pcurve intervals for an edge. Native pcurves can parameterize the
/// same edge with the opposite sign, and a stored use interval can wrap a
/// periodic pcurve's seam, so no single interval is authoritative. The stored
/// range and the edge interval (in either sign) are candidates; the check takes
/// the closest image. An untrimmed carrier domain is not an edge interval: the
/// STEP edge may select any sub-interval of that carrier through its vertices.
/// Such an interval is recovered independently from the shared 3D curve by
/// `edge_pcurve_parameter_ranges`.
fn pcurve_parameter_ranges(
    ctx: &DecodeContext<'_>,
    pcurve: &crate::geometry::pcurve::Pcurve,
    pcurve_range: Option<[f64; 2]>,
    edge_range: Option<[f64; 2]>,
) -> Result<Option<Vec<[f64; 2]>>, ResourceLimit> {
    let mut ranges = Vec::new();
    if let Some(range) = pcurve_range.or(pcurve
        .parameter_range()
        .map(crate::units::FiniteVector::get))
    {
        ranges.push(range);
    }
    if let Some([start, end]) = edge_range {
        ranges.extend([[start, end], [-start, -end]]);
    }
    ranges.extend(pcurve_parameter_extremes(ctx, pcurve)?);
    if !ranges.is_empty() {
        if let Some(domain) = pcurve.geometry.parameter_domain(ctx)? {
            ranges.push(domain.endpoints());
        }
    }
    Ok((!ranges.is_empty()).then_some(ranges))
}

struct SurfacePcurveContext<'index, 'model, P> {
    model: PassEvaluator<'index, 'model, P>,
    surface_id: &'index crate::ids::SurfaceId,
    geometry: &'index SurfaceGeometry,
}

/// Recover an edge interval from its mapped pcurve when the STEP topology does
/// not carry a usable parameter range. A declared range remains a candidate,
/// but malformed exports can retain a stale range while the carrier still
/// reaches the edge vertices on another interval. The 3D and surface-space
/// carriers can use different native parameterizations, so solve the mapped
/// pcurve at each vertex instead of copying a parameter from one carrier to
/// the other. `tolerance` is the topology allowance used for this inverse;
/// carrier fit tolerances are applied only after recovery. A direct conic
/// solve remains as a fallback for surfaces without a usable mapped inverse.
/// Several seeds preserve the correct branch for periodic carriers.
fn edge_pcurve_parameter_ranges(
    ctx: &DecodeContext<'_>,
    context: &SurfacePcurveContext<'_, '_, impl EvaluationWork>,
    curve_geometry: Option<&crate::geometry::CurveGeometry>,
    endpoints: [Point3; 2],
    first: &crate::geometry::pcurve::Pcurve,
    last: &crate::geometry::pcurve::Pcurve,
    tolerance: f64,
) -> Result<Option<Vec<[f64; 2]>>, ResourceLimit> {
    let [start, end] = endpoints;
    let mut start_parameters = Vec::new();
    for seed in pcurve_parameter_seeds_on_surface(ctx, context, first)? {
        if let Some(parameter) = mapped_pcurve_parameter_near_point(
            ctx,
            context,
            &first.geometry,
            start,
            seed,
            tolerance,
        )? {
            start_parameters.push(parameter);
        }
    }
    let start_parameters = unique(start_parameters, Some);
    let mut end_parameters = Vec::new();
    for seed in pcurve_parameter_seeds_on_surface(ctx, context, last)? {
        if let Some(parameter) =
            mapped_pcurve_parameter_near_point(ctx, context, &last.geometry, end, seed, tolerance)?
        {
            end_parameters.push(parameter);
        }
    }
    let end_parameters = unique(end_parameters, Some);
    let ranges = parameter_pairs(&start_parameters, &end_parameters);
    if !ranges.is_empty() {
        return Ok(Some(ranges));
    }
    drop(ranges);
    drop(start_parameters);
    drop(end_parameters);
    let Some(curve_geometry) = curve_geometry else {
        return Ok(None);
    };
    if !matches!(
        curve_geometry,
        crate::geometry::CurveGeometry::Solved(
            SolvedCurveGeometry::Circle(_)
                | SolvedCurveGeometry::Ellipse(_)
                | SolvedCurveGeometry::Parabola(_)
                | SolvedCurveGeometry::Hyperbola(_)
        )
    ) {
        return Ok(None);
    }
    let mut seeds = pcurve_parameter_seeds_on_surface(ctx, context, first)?;
    seeds.extend(pcurve_parameter_seeds_on_surface(ctx, context, last)?);
    let mut start_parameters = Vec::new();
    for seed in &seeds {
        if let Some(parameter) =
            curve_parameter_near_point(ctx, curve_geometry, start, seed.get(), tolerance)?
        {
            start_parameters.push(parameter);
        }
    }
    let start_parameters = unique(start_parameters, Some);
    let mut end_parameters = Vec::new();
    for seed in &seeds {
        if let Some(parameter) =
            curve_parameter_near_point(ctx, curve_geometry, end, seed.get(), tolerance)?
        {
            end_parameters.push(parameter);
        }
    }
    let end_parameters = unique(end_parameters, Some);
    let ranges = parameter_pairs(&start_parameters, &end_parameters);
    Ok((!ranges.is_empty()).then_some(ranges))
}

fn parameter_pairs(starts: &[FiniteReal], ends: &[FiniteReal]) -> Vec<[f64; 2]> {
    let mut pairs = Vec::new();
    for start in starts {
        for end in ends {
            pairs.push([start.get(), end.get()]);
        }
    }
    pairs
}

/// Find a pcurve parameter whose mapped surface point is near a topology
/// vertex. Newton steps use the pcurve tangent pushed through the surface
/// partials; a short backtracking search keeps the iteration on the selected
/// branch of a periodic or rational carrier.
fn mapped_pcurve_parameter_near_point(
    ctx: &DecodeContext<'_>,
    context: &SurfacePcurveContext<'_, '_, impl EvaluationWork>,
    pcurve_geometry: &PcurveGeometry,
    target: Point3,
    seed: FiniteReal,
    tolerance: f64,
) -> Result<Option<FiniteReal>, ResourceLimit> {
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Ok(None);
    }
    let domain = pcurve_geometry
        .parameter_domain(ctx)?
        .map(ParameterInterval::from);
    // A step projects onto the pcurve domain. Without a domain, a step past
    // the finite range reaches no pcurve point at a finite distance, so the
    // search ends there.
    let stepped = |parameter: FiniteReal, step: FiniteReal| match domain {
        Some(domain) => {
            Some(domain.project(ExtendedReal::stepped(parameter, FiniteReal::ONE, step)))
        }
        None => FiniteReal::new(parameter.get() - step.get()),
    };
    // A non-finite pcurve or surface point is evaluated as a finite one is;
    // the search reads its non-finite distance.
    let uv_at = |parameter: FiniteReal| match crate::eval::decode::pcurve_uv(
        ctx,
        pcurve_geometry,
        parameter.get(),
    ) {
        Ok(uv) => Ok(Some(uv.get())),
        Err(failure) => failure.non_finite(),
    };
    let point_at = |parameter: FiniteReal| -> Result<Option<Point3>, ResourceLimit> {
        let Some(uv) = uv_at(parameter)? else {
            return Ok(None);
        };
        let evaluated = if matches!(context.geometry, SurfaceGeometry::Solved(_)) {
            crate::eval::decode::surface_point(ctx, context.geometry, uv.u, uv.v)
        } else {
            context
                .model
                .surface_point(ctx, context.surface_id, uv.u, uv.v)
        };
        match evaluated {
            Ok(point) => Ok(Some(point.get())),
            Err(failure) => failure.non_finite(),
        }
    };
    // Only a Newton step reads the tangent pushed through the partials.
    let tangent_at = |parameter: FiniteReal| -> Result<Option<Vector3>, ResourceLimit> {
        let Some(uv) = uv_at(parameter)? else {
            return Ok(None);
        };
        let tangent_uv = match pcurve_tangent(ctx, pcurve_geometry, parameter.get()) {
            Ok(tangent) => tangent,
            Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit),
            Err(
                EvaluationFailure::NoValue
                | EvaluationFailure::NonFinite(_)
                | EvaluationFailure::WorkExhausted,
            ) => return Ok(None),
        };
        let evaluated = if matches!(context.geometry, SurfaceGeometry::Solved(_)) {
            crate::eval::surface_partials(ctx, context.geometry, uv.u, uv.v)
        } else {
            context
                .model
                .surface_partials(ctx, context.surface_id, uv.u, uv.v)
        };
        let partials = match evaluated {
            Ok(partials) => partials,
            Err(EvaluationFailure::ResourceLimit(limit)) => return Err(limit),
            Err(
                EvaluationFailure::NoValue
                | EvaluationFailure::NonFinite(_)
                | EvaluationFailure::WorkExhausted,
            ) => return Ok(None),
        };
        Ok(Some(Vector3::new(
            partials.du.x * tangent_uv.u + partials.dv.x * tangent_uv.v,
            partials.du.y * tangent_uv.u + partials.dv.y * tangent_uv.v,
            partials.du.z * tangent_uv.u + partials.dv.z * tangent_uv.v,
        )))
    };
    let mismatch = |point: Point3| Point3::distance(point, target);
    let mut parameter = domain.map_or(seed, |domain| {
        domain.project(ExtendedReal::from_finite(seed))
    });
    for _ in 0..32 {
        let Some(point) = point_at(parameter)? else {
            return Ok(None);
        };
        let error = mismatch(point);
        if error.is_finite() && error <= tolerance {
            return Ok(Some(parameter));
        }
        let Some(tangent) = tangent_at(parameter)? else {
            return Ok(None);
        };
        let Some(step) = crate::math::solve::projection_step(tangent, point.vector_from(target))
        else {
            return Ok(None);
        };
        let Some(mut candidate) = stepped(parameter, step) else {
            return Ok(None);
        };
        let Some(candidate_point) = point_at(candidate)? else {
            return Ok(None);
        };
        let mut candidate_error = mismatch(candidate_point);
        for _ in 0..12 {
            if candidate_error <= error {
                break;
            }
            // Both parameters lie in the domain, so their midpoint does too.
            candidate = candidate.midpoint(parameter);
            let Some(candidate_point) = point_at(candidate)? else {
                return Ok(None);
            };
            candidate_error = mismatch(candidate_point);
        }
        if candidate == parameter || !candidate_error.is_finite() || candidate_error >= error {
            return Ok(None);
        }
        parameter = candidate;
    }
    Ok(None)
}

fn unique<T>(
    values: impl IntoIterator<Item = T>,
    mut project: impl FnMut(T) -> Option<FiniteReal>,
) -> Vec<FiniteReal> {
    let mut unique = Vec::new();
    for value in values {
        let Some(value) = project(value) else {
            continue;
        };
        let mut present = false;
        for candidate in &unique {
            if *candidate == value {
                present = true;
                break;
            }
        }
        if !present {
            unique.push(value);
        }
    }
    unique
}

fn pcurve_parameter_seeds(
    ctx: &DecodeContext<'_>,
    pcurve: &crate::geometry::pcurve::Pcurve,
) -> Result<Vec<f64>, ResourceLimit> {
    let mut seeds = Vec::new();
    seeds.push(0.0);
    if let Some(range) = pcurve.parameter_range() {
        seeds.extend(range.get());
    }
    if let Some(domain) = pcurve.geometry.parameter_domain(ctx)? {
        let [start, end] = domain.endpoints();
        seeds.extend([start, start.midpoint(end), end]);
    }
    Ok(seeds)
}

fn pcurve_parameter_seeds_on_surface(
    ctx: &DecodeContext<'_>,
    context: &SurfacePcurveContext<'_, '_, impl EvaluationWork>,
    pcurve: &crate::geometry::pcurve::Pcurve,
) -> Result<Vec<FiniteReal>, ResourceLimit> {
    let mut seeds = pcurve_parameter_seeds(ctx, pcurve)?;
    let Some((origin, direction)) = pcurve.geometry.line_parameters(ctx)? else {
        return Ok(unique(seeds, FiniteReal::new));
    };
    if direction.u != 0.0
        && matches!(
            context.geometry.solved(),
            Some(SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_))
        )
    {
        // An antipodal vertex can be stationary for the projection from t=0.
        let quarter_turn = std::f64::consts::FRAC_PI_2 / direction.u;
        seeds.extend([quarter_turn, -quarter_turn]);
    }
    let domains = match context.geometry.solved() {
        Some(geometry) => solved_surface_parameter_domains(ctx, geometry)?,
        None => None,
    };
    let Some([[u_lower, u_upper], [v_lower, v_upper]]) = domains else {
        return Ok(unique(seeds, FiniteReal::new));
    };
    for boundary in [u_lower, u_lower.midpoint(u_upper), u_upper] {
        if direction.u != 0.0 {
            seeds.push((boundary - origin.u) / direction.u);
        }
    }
    for boundary in [v_lower, v_lower.midpoint(v_upper), v_upper] {
        if direction.v != 0.0 {
            seeds.push((boundary - origin.v) / direction.v);
        }
    }
    Ok(unique(seeds, FiniteReal::new))
}

fn solved_surface_parameter_domains(
    ctx: &DecodeContext<'_>,
    geometry: &SolvedSurfaceGeometry,
) -> Result<Option<[[f64; 2]; 2]>, ResourceLimit> {
    let _depth = ctx.enter_nested_limit("surface parameter domain nesting")?;

    Ok(match geometry {
        SolvedSurfaceGeometry::Nurbs(surface) => {
            let u_count = surface.u_count();
            let v_count = surface.v_count();
            match (
                nurbs_pcurve_parameter_domain(surface.u_degree(), surface.u_knots(), u_count),
                nurbs_pcurve_parameter_domain(surface.v_degree(), surface.v_knots(), v_count),
            ) {
                (Some(u), Some(v)) => Some([u.endpoints(), v.endpoints()]),
                _ => None,
            }
        }
        SolvedSurfaceGeometry::Transformed(placed) => {
            solved_surface_parameter_domains(ctx, placed.basis())?
        }
        SolvedSurfaceGeometry::Plane(_)
        | SolvedSurfaceGeometry::Cylinder(_)
        | SolvedSurfaceGeometry::Cone(_)
        | SolvedSurfaceGeometry::Sphere(_)
        | SolvedSurfaceGeometry::Torus(_)
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Unknown { .. } => None,
    })
}

/// Explicit trim metadata, if the pcurve carrier itself supplies it. A raw
/// NURBS knot domain is deliberately excluded: it bounds the carrier, not the
/// edge occurrence.
fn pcurve_parameter_extremes(
    ctx: &DecodeContext<'_>,
    pcurve: &crate::geometry::pcurve::Pcurve,
) -> Result<Option<[f64; 2]>, ResourceLimit> {
    match pcurve
        .parameter_range()
        .map(crate::units::FiniteVector::get)
    {
        Some(range) => Ok(Some(range)),
        None => pcurve.geometry.trim_range(ctx),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod parallel_tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    #[test]
    fn ordered_geometry_checks_preserve_partial_findings_and_work_caps() {
        let mut ir = crate::examples::unit_cube().unwrap();
        let p = ir.geometry.points[0].position().get();
        ir.geometry.points[0]
            .set_position(FinitePoint3::new(Point3::new(p.x, p.y, p.z + 1.0)).unwrap());
        let edges = ir.geometry.edges.clone();
        for _ in 0..24 {
            ir.geometry.edges.extend_from_slice(&edges);
        }
        let id: crate::ids::PcurveId = "test:model:pcurve#sample".try_into().unwrap();
        ir.geometry.pcurves.push(crate::geometry::pcurve::Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Nurbs {
                nurbs: crate::test_support::nurbs::pcurve(),
            },
            metadata: crate::geometry::pcurve::PcurveMetadata::default(),
        });
        let mut coedge = ir.geometry.coedges[0].clone();
        coedge.pcurves.push(crate::topology::PcurveUse {
            pcurve: id,
            isoparametric: None,
            parameter_range: None,
        });
        ir.geometry.coedges = vec![coedge; 260];
        let index = crate::index::ModelIndex::new_model_only(&ir);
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
        crate::test_support::evaluation_work::with_evaluation_cap(0, || {
            let serial = run(1, 256);
            assert!(serial
                .3
                .iter()
                .any(|finding| finding.severity == Severity::Warning));
            assert_eq!(serial, run(4, 256));
        });
    }

    #[test]
    fn procedural_support_check_preserves_order_and_refusals() {
        use crate::geometry::intersection_curves::{
            TolerantIntersectionConstruction, TolerantIntersectionParameterization,
        };
        use crate::geometry::procedural_curves::ProceduralCurveDefinition;
        use crate::geometry::ProceduralCurve;
        use crate::ids::ProceduralCurveId;

        let mut ir = crate::examples::unit_cube().unwrap();
        let supports = [
            ir.geometry.surfaces[0].id.clone(),
            ir.geometry.surfaces[1].id.clone(),
        ];
        let template_curve = ir.geometry.curves[0].clone();
        ir.geometry.curves.clear();
        ir.geometry.procedural_curves.clear();
        let pcurve = PcurveGeometry::Line(
            crate::geometry::pcurve::LinePcurve::try_new(
                crate::math::Point2::new(0.0, 0.0),
                crate::math::Point2::new(1.0, 0.0),
            )
            .unwrap(),
        );
        for i in 0..80_usize {
            let proc_id: ProceduralCurveId = format!("test:model:proc#{i}").try_into().unwrap();
            let curve_id: crate::ids::CurveId = format!("test:model:curve#{i}").try_into().unwrap();
            let mut curve = template_curve.clone();
            curve.id = curve_id.clone();
            let miss = if i % 7 == 0 { 10.0 } else { 0.0 };
            curve.geometry = crate::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Line(
                crate::geometry::analytic::LineCurve::try_new(
                    Point3::new(miss, 0.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            ));
            ir.geometry.curves.push(curve);
            ir.geometry
                .add_procedural_curve(
                    &curve_id,
                    ProceduralCurve::new(
                        proc_id,
                        ProceduralCurveDefinition::TolerantIntersection {
                            construction: TolerantIntersectionConstruction::try_new(
                                supports.clone(),
                                [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                                1.0e-4,
                            )
                            .unwrap(),
                            parameterization: Some(
                                TolerantIntersectionParameterization::try_new(
                                    [pcurve.clone(), pcurve.clone()],
                                    [0.0, 1.0],
                                )
                                .unwrap(),
                            ),
                            cache: None,
                        },
                    ),
                )
                .unwrap();
        }
        let index = crate::index::ModelIndex::new_model_only(&ir);
        let run = |workers, depth| {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::default();
            policy.limits.max_recursion_depth = depth;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let pass = ModelEvaluationPass::new();
            let mut findings = Vec::new();
            let result = check_procedural_support_consistency_on(
                &ctx,
                &index,
                &pass,
                &mut findings,
                workers,
            );
            pass.report(&mut findings);
            (
                result.map_err(|e| e.to_string()),
                ctx.resource_refusal(),
                findings,
            )
        };
        for depth in [0, 1, 256] {
            let serial = run(1, depth);
            assert_eq!(serial, run(4, depth), "depth={depth}");
            if depth == 0 {
                assert!(serial.1.is_some());
            }
            if depth == 256 {
                assert!(!serial.2.is_empty());
            }
        }
        crate::test_support::evaluation_work::with_evaluation_cap(0, || {
            let serial = run(1, 256);
            assert!(serial
                .2
                .iter()
                .any(|finding| finding.severity == Severity::Warning));
            assert_eq!(serial, run(4, 256));
        });
    }
}
