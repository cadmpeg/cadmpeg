// SPDX-License-Identifier: Apache-2.0
//! Replacement of the 3D carriers that do not hold their edge's tolerance.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::parallelism::Schedule;

use super::SampledRecovery;

/// The tolerant edges of a model whose 3D carrier does not hold their
/// tolerance, and that a coedge pcurve can replace.
pub struct TolerantEdges<'a> {
    records: cadmpeg_ir::index::records::TopologyRecords<'a>,
    unknown_curves: std::collections::HashSet<
        &'a cadmpeg_ir::ids::CurveId,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
    replaced: Vec<usize>,
}

impl<'a> TolerantEdges<'a> {
    /// Those whose curve is unknown, or a construction whose stored fit is wider
    /// than the edge tolerance.
    pub fn of(ir: &'a cadmpeg_ir::CadIr) -> Self {
        use cadmpeg_ir::eval::fraction_agreement::AGREEMENT_FRACTIONS;
        use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
        use cadmpeg_ir::identity_hash::FastBuildHasher;
        use std::collections::HashSet;

        let pcurve_edges: HashSet<_, FastBuildHasher> = ir
            .geometry
            .coedges
            .iter()
            .filter(|coedge| !coedge.pcurves.is_empty())
            .map(|coedge| &coedge.edge)
            .collect();
        let records = cadmpeg_ir::index::records::TopologyRecords::new(&ir.geometry);
        let mut unknown_curves = HashSet::with_hasher(FastBuildHasher::default());
        for curve in &ir.geometry.curves {
            if matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
            ) {
                unknown_curves.insert(&curve.id);
            }
        }
        let replaced: Vec<_> = ir
            .geometry
            .edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| {
                edge.tolerance.is_some()
                    && pcurve_edges.contains(&edge.id)
                    && edge.curve().is_some_and(|curve| {
                        unknown_curves.contains(curve)
                            || records.curves(curve.as_str()).is_some_and(|c| {
                                if let CurveGeometry::Procedural { construction, .. } = &c.geometry
                                {
                                    records
                                    .procedural_curves(construction.as_str())
                                    .and_then(
                                        cadmpeg_ir::geometry::ProceduralCurve::cache_fit_tolerance,
                                    )
                                    .is_some_and(|fit| {
                                        edge.tolerance.is_some_and(|t| fit.get() > t.get())
                                    })
                                } else {
                                    false
                                }
                            })
                    })
            })
            .map(|(ordinal, _)| ordinal)
            .collect();
        Self {
            records,
            unknown_curves,
            replaced,
        }
    }

    /// The places of the edges in the edge arena.
    pub fn replaced(&self) -> &[usize] {
        &self.replaced
    }

    /// Give each replaced edge of `document` its carrier in `ir` back unless the
    /// recovered curve leaves the carrier it replaces by more than twice the edge
    /// tolerance and is exact. `replaced_pairs` states the place of each edge in
    /// `ir` and in `document`.
    ///
    /// # Errors
    ///
    /// Returns [`ResourceLimit`] when an evaluation refuses to continue.
    pub fn verify(
        &self,
        ir: &cadmpeg_ir::CadIr,
        replaced_pairs: &[(usize, usize)],
        document: &mut cadmpeg_ir::CadIr,
        recovered_edges: &mut std::collections::HashSet<cadmpeg_ir::ids::EdgeId>,
        sampled: &mut SampledRecovery,
        context: &DecodeContext<'_>,
    ) -> Result<(), ResourceLimit> {
        if !replaced_pairs.is_empty() {
            check_replaced_agreements(
                ir,
                self,
                replaced_pairs,
                document,
                recovered_edges,
                &sampled.fits,
                context,
            )?;
            sampled.retain(|edge| recovered_edges.contains(edge));
        }
        Ok(())
    }
}

struct ReplacedAgreementCheck<'a, 'ir> {
    ir: &'a cadmpeg_ir::CadIr,
    prep: &'a TolerantEdges<'ir>,
    replaced_pairs: &'a [(usize, usize)],
    sampled_fits: &'a [cadmpeg_ir::ids::EdgeId],
    context: &'a DecodeContext<'a>,
}

fn check_replaced_agreements(
    ir: &cadmpeg_ir::CadIr,
    prep: &TolerantEdges<'_>,
    replaced_pairs: &[(usize, usize)],
    document: &mut cadmpeg_ir::CadIr,
    recovered_edges: &mut std::collections::HashSet<cadmpeg_ir::ids::EdgeId>,
    sampled_fits: &[cadmpeg_ir::ids::EdgeId],
    context: &DecodeContext<'_>,
) -> Result<(), ResourceLimit> {
    let check = ReplacedAgreementCheck {
        ir,
        prep,
        replaced_pairs,
        sampled_fits,
        context,
    };
    check_replaced_agreements_on(
        &check,
        document,
        recovered_edges,
        cadmpeg_core::parallelism(),
    )
}

fn check_replaced_agreements_on(
    check: &ReplacedAgreementCheck<'_, '_>,
    document: &mut cadmpeg_ir::CadIr,
    recovered_edges: &mut std::collections::HashSet<cadmpeg_ir::ids::EdgeId>,
    workers: usize,
) -> Result<(), ResourceLimit> {
    use cadmpeg_ir::identity_hash::FastBuildHasher;
    use std::collections::HashSet;

    enum EvalErr {
        Limit(ResourceLimit),
        NonFinite,
    }

    const SEARCH_SAMPLES: u32 = 32;

    let ir = check.ir;
    let prep = check.prep;
    let replaced_pairs = check.replaced_pairs;
    let sampled_fits = check.sampled_fits;
    let context = check.context;

    let sampled_fit_set: HashSet<&cadmpeg_ir::ids::EdgeId, FastBuildHasher> =
        sampled_fits.iter().collect();
    let needs_check = replaced_pairs.iter().any(|&(orig_ordinal, _)| {
        let original = &ir.geometry.edges[orig_ordinal];
        let unknown = original
            .curve()
            .is_some_and(|id| prep.unknown_curves.contains(id));
        !unknown && recovered_edges.contains(&original.id)
    });
    let new_index = needs_check.then(|| {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(document);
        index.warm_geometry();
        index
    });
    let check_one = |ctx: &DecodeContext<'_>,
                     orig_ordinal: usize,
                     doc_ordinal: usize|
     -> Result<bool, ResourceLimit> {
        let original = &ir.geometry.edges[orig_ordinal];
        let replacement = &document.geometry.edges[doc_ordinal];
        let Some(old_range) = original
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get)
        else {
            return Ok(false);
        };
        let Some(new_range) = replacement
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get)
        else {
            return Ok(false);
        };
        let Some(tolerance) = original
            .tolerance
            .map(cadmpeg_ir::scalar::PositiveLength::get)
        else {
            return Ok(false);
        };
        let Some(old_solved) = original
            .curve()
            .and_then(|id| prep.records.curves(id.as_str()))
            .and_then(|c| c.geometry.solved_cache())
        else {
            return Ok(false);
        };
        let Some(replacement_curve) = replacement.curve() else {
            return Ok(false);
        };
        let Some(index) = new_index.as_ref() else {
            return Ok(false);
        };
        let eval_old = |fraction: f64| {
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                old_solved,
                old_range[0] * (1.0 - fraction) + old_range[1] * fraction,
            ))
        };
        let eval_new = |fraction: f64| {
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::model_curve_point_by_id(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                index,
                replacement_curve,
                new_range[0] * (1.0 - fraction) + new_range[1] * fraction,
            ))
        };
        let limit = 2.0 * tolerance;
        let Some(old0) = eval_old(0.0)? else {
            return Ok(false);
        };
        let Some(new0) = eval_new(0.0)? else {
            return Ok(false);
        };
        let Some(new1) = eval_new(1.0)? else {
            return Ok(false);
        };
        if old0.get().distance(new0.get()) > limit && old0.get().distance(new1.get()) > limit {
            return Ok(true);
        }
        let mut old_pts = [old0.get(); 5];
        let mut new_pts = [new0.get(); 5];
        new_pts[4] = new1.get();
        for (i, &fraction) in AGREEMENT_FRACTIONS.iter().enumerate().skip(1) {
            let Some(old) = eval_old(fraction)? else {
                return Ok(false);
            };
            old_pts[i] = old.get();
            if i < 4 {
                let Some(new_pt) = eval_new(fraction)? else {
                    return Ok(false);
                };
                new_pts[i] = new_pt.get();
            }
        }
        let close_forward = old_pts
            .iter()
            .zip(&new_pts)
            .all(|(a, b)| a.distance(*b) <= limit);
        if close_forward {
            return Ok(false);
        }
        let close_reverse = old_pts
            .iter()
            .zip(new_pts.iter().rev())
            .all(|(a, b)| a.distance(*b) <= limit);
        if close_reverse {
            return Ok(false);
        }
        let min_distance =
            |target: cadmpeg_ir::math::Point3,
             eval: &dyn Fn(
                f64,
            )
                -> Result<Option<cadmpeg_ir::scalar::FinitePoint3>, ResourceLimit>|
             -> Result<Option<f64>, ResourceLimit> {
                match cadmpeg_ir::numeric::minimum::sampled(
                    [0.0, 1.0],
                    SEARCH_SAMPLES,
                    40,
                    limit,
                    |f| {
                        eval(f)
                            .map_err(EvalErr::Limit)?
                            .map(|pt| pt.get().distance(target))
                            .ok_or(EvalErr::NonFinite)
                    },
                ) {
                    Ok(found) => Ok(found.map(|m| m.value)),
                    Err(EvalErr::NonFinite) => Ok(None),
                    Err(EvalErr::Limit(limit)) => Err(limit),
                }
            };
        for &target in &old_pts {
            let Some(d) = min_distance(target, &eval_new)? else {
                return Ok(false);
            };
            if d > limit {
                return Ok(true);
            }
        }
        for &target in &new_pts {
            let Some(d) = min_distance(target, &eval_old)? else {
                return Ok(false);
            };
            if d > limit {
                return Ok(true);
            }
        }
        Ok(false)
    };

    let eligible_indices: Vec<usize> = replaced_pairs
        .iter()
        .enumerate()
        .filter(|&(_, &(orig_ordinal, _))| {
            let original = &ir.geometry.edges[orig_ordinal];
            let unknown = original
                .curve()
                .is_some_and(|id| prep.unknown_curves.contains(id));
            !unknown && recovered_edges.contains(&original.id)
        })
        .map(|(idx, _)| idx)
        .collect();
    let checked = context.try_map_ordered_with(
        Schedule::at_once(workers),
        &eligible_indices,
        |ctx, &pair_idx| {
            let (orig_ordinal, doc_ordinal) = replaced_pairs[pair_idx];
            check_one(ctx, orig_ordinal, doc_ordinal)
        },
    )?;
    let mut agreements = vec![None; replaced_pairs.len()];
    for (&pair_idx, disagrees) in eligible_indices.iter().zip(checked) {
        agreements[pair_idx] = Some(disagrees);
    }

    let mut restore = Vec::new();
    for (pair_idx, &(orig_ordinal, doc_ordinal)) in replaced_pairs.iter().enumerate() {
        let original = &ir.geometry.edges[orig_ordinal];
        if let Some(disagrees) = agreements[pair_idx] {
            if !disagrees || sampled_fit_set.contains(&original.id) {
                recovered_edges.remove(&original.id);
            }
        }
        if !recovered_edges.contains(&document.geometry.edges[doc_ordinal].id) {
            restore.push((orig_ordinal, doc_ordinal));
        }
    }
    drop(new_index);
    for (orig_ordinal, doc_ordinal) in restore {
        document.geometry.edges[doc_ordinal].carrier =
            ir.geometry.edges[orig_ordinal].carrier.clone();
    }
    Ok(())
}

#[cfg(test)]
mod tests;
