// SPDX-License-Identifier: Apache-2.0
//! Edge-layer transfer: curve-plan merging, support resolution, and the
//! edge/curve/procedural-curve emit pass.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::procedural_curves::{
    DirectedParameterRange, ProceduralCurveDefinition, SupportPcurve,
};
use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, EdgeId, ProceduralCurveId, SurfaceId, VertexId};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Edge;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use super::super::graph::{bounded_occurrence_range, B5Graph};
use super::{B5Support, CurvePlan, SurfacePlan, TransferPlan};
use crate::assemble::cgm_source;
use crate::math::distance;

const EPS_SUPPORT_ENDPOINT: f64 = 1.0e-6;

pub(super) fn merge_curve_plan(
    plans: &mut HashMap<u32, CurvePlan>,
    conflicts: &mut HashSet<u32>,
    edge: u32,
    candidate: CurvePlan,
) {
    if conflicts.contains(&edge) {
        return;
    }
    let Some(existing) = plans.get_mut(&edge) else {
        plans.insert(edge, candidate);
        return;
    };
    let range_conflict = existing
        .parameter_range
        .zip(candidate.parameter_range)
        .is_some_and(|(left, right)| left != right);
    let cache_tolerance_conflict = existing
        .cache_fit_tolerance
        .zip(candidate.cache_fit_tolerance)
        .is_some_and(|(left, right)| left != right);
    if existing.geometry != candidate.geometry || range_conflict || cache_tolerance_conflict {
        conflicts.insert(edge);
        plans.remove(&edge);
        return;
    }
    if existing.parameter_range.is_none() {
        existing.parameter_range = candidate.parameter_range;
    }
    if existing.cache_fit_tolerance.is_none() {
        existing.cache_fit_tolerance = candidate.cache_fit_tolerance;
    }
}

fn curve_plan_parameter_range(plan: &CurvePlan) -> Option<[f64; 2]> {
    plan.parameter_range.or_else(|| {
        let Some(SolvedCurveGeometry::Nurbs(curve)) = plan.geometry.solved() else {
            return None;
        };
        let degree = usize::try_from(curve.degree()).ok()?;
        Some([
            *curve.knots().get(degree)?,
            *curve
                .knots()
                .len()
                .checked_sub(degree + 1)
                .and_then(|index| curve.knots().get(index))?,
        ])
    })
}

pub(super) fn ordered_subrange(
    parameters: [FiniteReal; 2],
    domain: [FiniteReal; 2],
) -> Option<[FiniteReal; 2]> {
    let parameters = bounded_occurrence_range(parameters, domain)?;
    Some(if parameters[0] < parameters[1] {
        parameters
    } else {
        [parameters[1], parameters[0]]
    })
}

pub(super) fn b5_edge_support_definition(
    supports: &[B5Support],
    surface_ids: &HashMap<u32, SurfaceId>,
    pcurves: &BTreeMap<u32, (PcurveGeometry, bool, [FiniteReal; 2])>,
    solved_parameter_range: Option<[f64; 2]>,
) -> Option<(
    cadmpeg_ir::ids::IdentityNamespace,
    ProceduralCurveDefinition,
)> {
    let ([first] | [first, _]) = supports else {
        return None;
    };
    if supports.iter().any(|(_, pcurve, range)| {
        pcurves
            .get(pcurve)
            .is_none_or(|(_, _, domain)| bounded_occurrence_range(*range, *domain).is_none())
    }) {
        return None;
    }
    let parameter_range = solved_parameter_range.unwrap_or_else(|| {
        if first.2[0] < first.2[1] && supports.iter().skip(1).all(|support| support.2 == first.2) {
            first.2.map(FiniteReal::get)
        } else {
            [0.0, 1.0]
        }
    });
    let mut sides = std::array::from_fn(|_| IntcurveSupportSide {
        surface: None,
        pcurve: None,
    });
    for (side, (surface, pcurve, support_range)) in sides.iter_mut().zip(supports) {
        let surface_id = surface_ids.get(surface)?;
        side.surface = Some(surface_id.clone());
        let support_range = support_range.map(FiniteReal::get);
        let mapped_range = (support_range != parameter_range)
            .then(|| DirectedParameterRange::new(support_range).ok())
            .flatten();
        let (geometry, _, _) = pcurves.get(pcurve)?;
        side.pcurve = Some(SupportPcurve::new(geometry.clone(), mapped_range));
    }
    let context = IntcurveSupportContext::without_discontinuities(sides, parameter_range).ok();
    let context = context?;
    if supports.len() == 2 && supports[0].0 != supports[1].0 {
        Some((
            cadmpeg_ir::identity_namespace!("catia", "b5", "intersection"),
            ProceduralCurveDefinition::Intersection {
                context,
                asm: None,
                cache: None,
            },
        ))
    } else {
        Some((
            cadmpeg_ir::identity_namespace!("catia", "b5", "surface-curve"),
            ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric {
                    context,
                    tail: None,
                },

                fit_tolerance: None,
            },
        ))
    }
}

/// Lifted endpoints keyed by surface, pcurve, and range bits.
type LiftedEndpoints = HashMap<(u32, u32, [u64; 2]), Option<[[f64; 3]; 2]>>;

/// Lifted support endpoints, evaluated once per support. A support whose
/// range was reversed reads the reversed endpoints of its earlier lift.
pub(super) struct SupportLifts<'a, 'ctx> {
    ctx: &'a cadmpeg_core::decode::DecodeContext<'ctx>,
    surfaces: &'a BTreeMap<u32, SurfacePlan>,
    pcurves: &'a BTreeMap<u32, (PcurveGeometry, bool, [FiniteReal; 2])>,
    lifted: std::cell::RefCell<LiftedEndpoints>,
}

impl<'a, 'ctx> SupportLifts<'a, 'ctx> {
    pub(super) fn new(
        ctx: &'a cadmpeg_core::decode::DecodeContext<'ctx>,
        surfaces: &'a BTreeMap<u32, SurfacePlan>,
        pcurves: &'a BTreeMap<u32, (PcurveGeometry, bool, [FiniteReal; 2])>,
    ) -> Self {
        Self {
            ctx,
            surfaces,
            pcurves,
            lifted: std::cell::RefCell::default(),
        }
    }

    /// [`b5_support_endpoints`] of `support`.
    pub(super) fn endpoints(
        &self,
        support: &B5Support,
    ) -> Result<Option<[[f64; 3]; 2]>, cadmpeg_core::CodecError> {
        let (surface, pcurve, range) = *support;
        let [start, end] = range.map(|parameter| parameter.get().to_bits());
        if let Some(lifted) = self.lifted.borrow().get(&(surface, pcurve, [start, end])) {
            return Ok(*lifted);
        }
        if let Some(lifted) = self.lifted.borrow().get(&(surface, pcurve, [end, start])) {
            return Ok(lifted.map(|[first, last]| [last, first]));
        }
        let lifted = b5_support_endpoints(self.ctx, support, self.surfaces, self.pcurves)?;
        self.lifted
            .borrow_mut()
            .insert((surface, pcurve, [start, end]), lifted);
        Ok(lifted)
    }
}

pub(super) fn b5_supports_follow_edge(
    lifts: &SupportLifts<'_, '_>,
    supports: &[B5Support],
    endpoints: [[f64; 3]; 2],
    tolerances: [f64; 2],
) -> Result<bool, cadmpeg_core::CodecError> {
    for support in supports {
        let Some([start, end]) = lifts.endpoints(support)? else {
            return Ok(false);
        };
        if !(distance(start, endpoints[0]) <= tolerances[0]
            && distance(end, endpoints[1]) <= tolerances[1])
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn orient_b5_supports_to_edge(
    lifts: &SupportLifts<'_, '_>,
    supports: &mut [B5Support],
    endpoints: [[f64; 3]; 2],
    tolerances: [f64; 2],
) -> Result<(), cadmpeg_core::CodecError> {
    for support in supports {
        let Some([start, end]) = lifts.endpoints(support)? else {
            continue;
        };
        let forward_residuals = [distance(start, endpoints[0]), distance(end, endpoints[1])];
        let reversed_residuals = [distance(end, endpoints[0]), distance(start, endpoints[1])];
        let forward = forward_residuals
            .iter()
            .zip(tolerances)
            .all(|(residual, tolerance)| *residual <= tolerance);
        let reversed = reversed_residuals
            .iter()
            .zip(tolerances)
            .all(|(residual, tolerance)| *residual <= tolerance);
        let reversed_is_closer = reversed_residuals[0].max(reversed_residuals[1])
            < forward_residuals[0].max(forward_residuals[1]);
        if reversed && (!forward || reversed_is_closer) {
            support.2.swap(0, 1);
        }
    }
    Ok(())
}

pub(super) fn b5_supports_agree(
    lifts: &SupportLifts<'_, '_>,
    supports: &[B5Support],
) -> Result<bool, cadmpeg_core::CodecError> {
    let mut supports = supports.iter();
    let Some(first) = supports.next() else {
        return Ok(false);
    };
    let Some(reference) = lifts.endpoints(first)? else {
        return Ok(false);
    };
    for support in supports {
        let Some(candidate) = lifts.endpoints(support)? else {
            return Ok(false);
        };
        let endpoint_error =
            distance(reference[0], candidate[0]).max(distance(reference[1], candidate[1]));
        if endpoint_error
            .partial_cmp(&EPS_SUPPORT_ENDPOINT)
            .is_none_or(std::cmp::Ordering::is_gt)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn b5_support_endpoints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    (surface, pcurve, range): &(u32, u32, [FiniteReal; 2]),
    surfaces: &BTreeMap<u32, SurfacePlan>,
    pcurves: &BTreeMap<u32, (PcurveGeometry, bool, [FiniteReal; 2])>,
) -> Result<Option<[[f64; 3]; 2]>, cadmpeg_core::CodecError> {
    let Some(surface) = surfaces.get(surface) else {
        return Ok(None);
    };
    let Some((pcurve, _, domain)) = pcurves.get(pcurve) else {
        return Ok(None);
    };
    if bounded_occurrence_range(*range, *domain).is_none() {
        return Ok(None);
    }
    let lifted = range.map(
        |parameter| -> Result<Option<[f64; 3]>, cadmpeg_core::CodecError> {
            let Some(uv) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::pcurve_uv(ctx, pcurve, parameter.get()),
                )?)?
            else {
                return Ok(None);
            };
            // A non-finite support point is compared as a finite one is.
            let point = match cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::surface_point(ctx, &surface.geometry, uv.u, uv.v),
            )? {
                Ok(point) => point.get(),
                Err(failure) => match failure.non_finite()? {
                    Some(point) => point,
                    None => return Ok(None),
                },
            };
            Ok(Some([point.x, point.y, point.z]))
        },
    );
    let [start, end] = lifted;
    let [Some(start), Some(end)] = [start?, end?] else {
        return Ok(None);
    };
    Ok(Some([start, end]))
}

pub(super) fn b5_supports_follow_curve(
    lifts: &SupportLifts<'_, '_>,
    supports: &[B5Support],
    curve: &CurvePlan,
) -> Result<bool, cadmpeg_core::CodecError> {
    const EXACT_TOLERANCE: f64 = 1.0e-6;
    let ctx = lifts.ctx;

    let Some(range) = curve_plan_parameter_range(curve) else {
        return Ok(false);
    };
    let solved = range.map(|parameter| -> Result<_, cadmpeg_core::CodecError> {
        Ok(cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::curve_point(
                ctx,
                &curve.geometry,
                parameter,
            ))?,
        )?)
    });
    let [start, end] = solved;
    let [Some(solved_start), Some(solved_end)] = [start?, end?] else {
        return Ok(false);
    };
    for support in supports {
        let Some([start, end]) = lifts.endpoints(support)? else {
            return Ok(false);
        };
        let endpoint_error = distance([solved_start.x, solved_start.y, solved_start.z], start)
            .max(distance([solved_end.x, solved_end.y, solved_end.z], end));
        if endpoint_error
            .partial_cmp(&EXACT_TOLERANCE)
            .is_none_or(std::cmp::Ordering::is_gt)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Emit the edges, their lifted 3D curves, and any procedural curve
/// definitions, returning the map from native edge id to emitted [`EdgeId`].
pub(super) fn emit_edges(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    graph: &B5Graph,
    payload: &cadmpeg_ir::ids::UnknownId,
    plan: &mut TransferPlan,
    surface_ids: &HashMap<u32, SurfaceId>,
    admission: &mut crate::families::FamilyEntityAdmission<'_, '_>,
) -> Result<HashMap<u32, EdgeId>, cadmpeg_core::CodecError> {
    let mut edge_id_map = HashMap::new();
    let edge_ids = std::mem::take(&mut plan.edge_ids);
    // This loop only appends curves and edges, so one index admits every
    // procedural curve without rescanning the curve arena.
    let mut procedural_admission =
        cadmpeg_ir::document::procedural::ProceduralAdmission::new(&ir.geometry);
    for edge_id in edge_ids {
        let index = cadmpeg_core::decode::index_from_u32(edge_id);
        let id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "edge"),
            index,
            EdgeId::mint,
        )?;
        let curve_id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "curve"),
            index,
            CurveId::mint,
        )?;
        let endpoints = graph.vertices.edges()[&edge_id]
            .map(|vertex| vertex.combined_index(graph.vertices.raw_points().len()));
        let curve_plan = if let Some(plan) = plan.edge_curve_plan.remove(&edge_id) {
            plan
        } else {
            CurvePlan {
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                    record: Some(payload.clone()),
                }),
                parameter_range: None,
                cache_fit_tolerance: None,
            }
        };

        let helix = plan.edge_helix_plan.remove(&edge_id);
        let edge_range = curve_plan.parameter_range;
        let support_curve_range = curve_plan_parameter_range(&curve_plan);
        let cache_fit_tolerance = curve_plan.cache_fit_tolerance;
        let geometry = curve_plan.geometry;
        annotations.exactness(
            &curve_id,
            if matches!(
                geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
            ) {
                Exactness::Unknown
            } else {
                Exactness::Derived
            },
        );
        if !matches!(
            geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
        ) {
            annotations.derived(&curve_id, "geometry")?;
        }
        let model_curve_id = curve_id.clone();
        admission.charge()?;
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: model_curve_id,
            geometry,
            source_object: Some(cgm_source("edge", edge_id)?),
        });
        let procedural = if let Some(helix) = helix {
            Some((
                cadmpeg_ir::identity_namespace!("catia", "b5", "helix"),
                helix.definition,
            ))
        } else if plan.exact_support_edges.contains(&edge_id)
            && plan.exact_support_curves.contains(&edge_id)
        {
            if let Some(supports) = plan.edge_support_plan.get(&edge_id) {
                b5_edge_support_definition(
                    supports,
                    surface_ids,
                    &plan.pcurve_plan,
                    support_curve_range,
                )
            } else {
                None
            }
        } else {
            None
        };
        if let Some((namespace, definition)) = procedural {
            let procedural_id =
                crate::resource::compose_index_id(&namespace, index, ProceduralCurveId::mint)?;
            annotations.exactness(&procedural_id, Exactness::Derived);
            annotations.derived(&procedural_id, "definition")?;
            let mut definition = definition;
            if let Some(tolerance) = cache_fit_tolerance {
                definition
                    .set_legacy_cache(cadmpeg_ir::geometry::legacy_cache::LegacyCache::new(
                        tolerance,
                    ))
                    .map_err(cadmpeg_core::CodecError::malformed)?;
            }
            let procedural = ProceduralCurve::new(procedural_id, definition);

            let owner = curve_id.clone();
            admission.charge()?;
            let _attached = procedural_admission.add_curve(&mut ir.geometry, &owner, procedural)?;
        }
        annotations.exactness(&id, Exactness::ByteExact);
        for field in ["ends.start", "ends.end"] {
            annotations.derived(&id, field)?;
        }
        if edge_range.is_some() {
            annotations.derived(&id, "carrier.param_range")?;
        }
        let map_id = id.clone();
        edge_id_map.insert(edge_id, map_id);
        let start = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "vertex"),
            endpoints[0],
            VertexId::mint,
        )?;
        let end = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "vertex"),
            endpoints[1],
            VertexId::mint,
        )?;
        admission.charge()?;
        ir.geometry.edges.push(Edge {
            id,
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), edge_range)
                .map_err(cadmpeg_core::CodecError::malformed)?,
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(start, end)),
            tolerance: None,
        });
    }
    Ok(edge_id_map)
}

#[cfg(test)]
mod endpoint_admission_tests {
    use super::b5_support_endpoints;
    use crate::families::b5::transfer::SurfacePlan;
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use std::collections::BTreeMap;

    #[test]
    fn b5_support_endpoints_propagate_caller_depth_refusal() {
        let surfaces = BTreeMap::from([(
            10,
            SurfacePlan {
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("plane"),
                )),
                procedure: None,
            },
        )]);
        let range = crate::test_support::test_b5::finite_pair([0.0, 1.0]);
        let pcurves = BTreeMap::from([(
            20,
            (
                PcurveGeometry::Line(
                    LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0))
                        .expect("line"),
                ),
                false,
                range,
            ),
        )]);
        crate::test_support::with_depth_limit(0, |ctx| {
            let error = b5_support_endpoints(ctx, &(10, 20, range), &surfaces, &pcurves)
                .expect_err("caller depth refuses surface evaluation");
            let cadmpeg_core::CodecError::ResourceLimit(limit) = error else {
                panic!("resource refusal required")
            };
            assert_eq!(
                limit.dimension,
                cadmpeg_core::decode::ResourceDimension::RecursionDepth
            );
            assert_eq!(ctx.resource_refusal(), Some(limit));
        });
    }
}
