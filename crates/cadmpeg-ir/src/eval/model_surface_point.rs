// SPDX-License-Identifier: Apache-2.0
//! Model surface point evaluation across stored and procedural carriers.

use super::admission::{self, EvaluationRefusal};
use super::cacheless_constant_rolling_ball_section;
use super::cacheless_law_sweep_point;
use super::cacheless_variable_blend_point;
use super::constant_rolling_ball_first_order;
use super::model_axis_revolution_jet;
use super::model_axis_revolution_point;
use super::model_linear_sweep_jet;
use super::model_linear_sweep_point;
use super::model_native_extrusion_point;
use super::model_native_revolution_point;
use super::model_ruled_surface_jet;
use super::model_sum_surface_jet;
use super::model_surface_jet_by_id;
use super::model_surface_point;
use super::offset;
use super::placed_reach;
use super::placed_vectors;
use super::record_u_interval;
use super::refusal_of;
use super::revision_surface_tail_has_current_cache;
use super::rolling_ball_jet_point;
use super::scale_vector;
use super::spine_rolling_ball::spine_rolling_ball_point;
use super::subset_support_parameters_with_derivatives;
use super::surface_first_order;
use super::sweep_has_current_cache;
use super::unit_cross_direction;
use super::variable_blend_has_current_cache;
use super::EvaluationFailure;
use super::ModelEvaluationDepthGuard;
use super::ModelEvaluationIdentity;
use super::PartialOrder;
use super::UNREACHED_POINT;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use crate::math::{Point3, Vector3};
use crate::units::{FinitePoint3, FiniteVector3};

pub(super) fn model_surface_point_by_id_inner<'ir>(
    admission: admission::EvaluationAdmission<'_, '_>,
    index: &crate::index::ModelIndex<'ir>,
    surface: &crate::ids::SurfaceId,
    u: f64,
    v: f64,
    selected: Option<&crate::index::SurfaceLookup<'ir>>,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    /// An arm's point, admitted where the arm computes it raw, and the
    /// support's oriented unit normal for an offset that reads it.
    struct SurfaceEvaluation {
        /// The point, or the non-finite point the arm reached.
        point: Result<FinitePoint3, Point3>,
        /// The oriented unit normal, or why it has none: an arm that forms
        /// no normal, and an evaluation whose reader reads none, have no
        /// value.
        oriented_normal: Result<Vector3, EvaluationFailure<()>>,
        /// Refusal of work or scratch used by the selected carrier or
        /// support.
        refusal: Option<EvaluationRefusal>,
    }

    fn refused(refusal: impl Into<EvaluationRefusal>) -> SurfaceEvaluation {
        let refusal = refusal.into();
        SurfaceEvaluation {
            point: Err(UNREACHED_POINT),
            oriented_normal: Err(refusal.into()),
            refusal: Some(refusal),
        }
    }

    /// Admit a point an arm computes raw, keeping the non-finite point.
    fn evaluated(point: Point3) -> Result<FinitePoint3, Point3> {
        FinitePoint3::new(point).ok_or(point)
    }

    /// The point of an evaluation, finite or not.
    fn reached(point: Result<FinitePoint3, Point3>) -> Point3 {
        point.map_or_else(|point| point, FinitePoint3::get)
    }

    /// The evaluation of an arm that forms its point alone.
    fn point_evaluation(
        point: Result<FinitePoint3, EvaluationFailure<Point3>>,
    ) -> Option<SurfaceEvaluation> {
        let point = match point {
            Ok(point) => Ok(point),
            Err(EvaluationFailure::NonFinite(point)) => Err(point),
            Err(EvaluationFailure::NoValue) => return None,
            Err(EvaluationFailure::ResourceLimit(limit)) => return Some(refused(limit)),
            Err(EvaluationFailure::WorkExhausted) => {
                return Some(refused(EvaluationRefusal::WorkExhausted))
            }
        };
        Some(SurfaceEvaluation {
            point,
            oriented_normal: Err(EvaluationFailure::NoValue),
            refusal: None,
        })
    }

    /// The evaluation of a construction that falls back to its current
    /// cache: the cache's point where it has one, otherwise the construction's
    /// point outside the finite range, otherwise the cache's point outside the
    /// finite range.
    fn cache_fallback(
        construction: EvaluationFailure<Point3>,
        cached: Option<SurfaceEvaluation>,
    ) -> Option<SurfaceEvaluation> {
        if let Some(refusal) = cached.as_ref().and_then(|evaluation| evaluation.refusal) {
            return Some(refused(refusal));
        }
        match (cached, construction) {
            (_, EvaluationFailure::ResourceLimit(limit)) => Some(refused(limit)),
            (_, EvaluationFailure::WorkExhausted) => {
                Some(refused(EvaluationRefusal::WorkExhausted))
            }
            (Some(cached), _) if cached.point.is_ok() => Some(cached),
            (_, EvaluationFailure::NonFinite(point)) => Some(SurfaceEvaluation {
                point: Err(point),
                oriented_normal: Err(EvaluationFailure::NonFinite(())),
                refusal: None,
            }),
            (cached, EvaluationFailure::NoValue) => cached,
        }
    }

    /// The oriented unit normal of first partials: their cross product,
    /// reversed where `reversed` is set. A normal whose direction is zero
    /// has no value.
    fn oriented_normal(
        first: Result<[FiniteVector3; 2], EvaluationFailure<()>>,
        reversed: bool,
    ) -> Result<Vector3, EvaluationFailure<()>> {
        let [du, dv] = first?;
        let cross = du.get().cross(dv.get());
        let magnitude = cross.norm();
        let normal = if magnitude.is_finite() && magnitude > 0.0 {
            Vector3::new(
                cross.x / magnitude,
                cross.y / magnitude,
                cross.z / magnitude,
            )
        } else {
            unit_cross_direction(du, dv)?
        };
        Ok(if reversed {
            scale_vector(normal, -1.0)
        } else {
            normal
        })
    }

    fn jet_evaluation(
        jet: Result<super::SurfaceJet, EvaluationFailure<Point3>>,
    ) -> Option<SurfaceEvaluation> {
        let jet = match jet {
            Ok(jet) => jet,
            Err(failure) => return point_evaluation(Err(failure)),
        };
        let oriented_normal = oriented_normal(jet.first, false);
        if let Some(refusal) = refusal_of(&oriented_normal) {
            return Some(refused(refusal));
        }
        Some(SurfaceEvaluation {
            point: Ok(jet.point),
            oriented_normal,
            refusal: None,
        })
    }

    /// A stored cache's point and unit normal from the same first partials.
    fn cache_evaluation(
        admission: admission::EvaluationAdmission<'_, '_>,
        geometry: &SurfaceGeometry,
        u: f64,
        v: f64,
    ) -> Option<SurfaceEvaluation> {
        let (point, first) = match surface_first_order(admission, geometry, u, v) {
            Ok(order) => (Ok(order.point), order.first),
            Err(EvaluationFailure::NonFinite(point)) => {
                (Err(point), Err(EvaluationFailure::NonFinite(())))
            }
            Err(EvaluationFailure::NoValue) => return None,
            Err(EvaluationFailure::ResourceLimit(limit)) => return Some(refused(limit)),
            Err(EvaluationFailure::WorkExhausted) => {
                return Some(refused(EvaluationRefusal::WorkExhausted))
            }
        };
        let oriented_normal = first.and_then(|[du, dv]| {
            du.get()
                .cross(dv.get())
                .unit()
                .ok_or(EvaluationFailure::NoValue)
        });
        if let Some(refusal) = refusal_of(&oriented_normal) {
            return Some(refused(refusal));
        }
        Some(SurfaceEvaluation {
            point,
            oriented_normal,
            refusal: None,
        })
    }

    /// A directly stored carrier's point and, for a reader that reads it,
    /// its oriented unit normal. The point is evaluated alone where no normal
    /// is read; otherwise it is the point of the first partials, which leave
    /// the point finite where they leave the finite range.
    fn direct_evaluation(
        admission: admission::EvaluationAdmission<'_, '_>,
        geometry: &SurfaceGeometry,
        u: f64,
        v: f64,
        normal: bool,
    ) -> Option<SurfaceEvaluation> {
        if !normal {
            return point_evaluation(crate::eval::decode::surface_point(
                admission, geometry, u, v,
            ));
        }
        let order = match surface_first_order(admission, geometry, u, v) {
            Ok(order) => order,
            Err(EvaluationFailure::ResourceLimit(limit)) => return Some(refused(limit)),
            Err(EvaluationFailure::WorkExhausted) => {
                return Some(refused(EvaluationRefusal::WorkExhausted))
            }
            Err(EvaluationFailure::NoValue) => return None,
            Err(EvaluationFailure::NonFinite(point)) => {
                return Some(SurfaceEvaluation {
                    point: Err(point),
                    oriented_normal: Err(EvaluationFailure::NonFinite(())),
                    refusal: None,
                })
            }
        };
        let reversed = matches!(
            geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) if nurbs.normal_reversed()
        );
        let oriented_normal = oriented_normal(order.first, reversed);
        if let Some(refusal) = refusal_of(&oriented_normal) {
            return Some(refused(refusal));
        }
        Some(SurfaceEvaluation {
            point: Ok(order.point),
            oriented_normal,
            refusal: None,
        })
    }

    /// A stored cache evaluated to the order its reader needs.
    fn cache_for_reader(
        admission: admission::EvaluationAdmission<'_, '_>,
        geometry: &SurfaceGeometry,
        u: f64,
        v: f64,
        normal: bool,
    ) -> Option<SurfaceEvaluation> {
        if normal {
            cache_evaluation(admission, geometry, u, v)
        } else {
            direct_evaluation(admission, geometry, u, v, false)
        }
    }

    /// The offset of a support whose normal has no value: a support point
    /// outside the finite range, and a normal outside it, reach no offset
    /// coordinate; a finite support point without a normal has no offset.
    fn offset_without_normal(
        support: &SurfaceEvaluation,
        failure: EvaluationFailure<()>,
    ) -> Option<SurfaceEvaluation> {
        if let Some(refusal) = failure.refusal().or(support.refusal) {
            return Some(refused(refusal));
        }
        (support.point.is_err() || failure == EvaluationFailure::NonFinite(())).then_some(
            SurfaceEvaluation {
                point: Err(Point3::new(f64::NAN, f64::NAN, f64::NAN)),
                oriented_normal: Err(EvaluationFailure::NonFinite(())),
                refusal: None,
            },
        )
    }

    /// The evaluation of `surface_id` at `(u, v)`, with the oriented normal
    /// where `normal` is set: an offset reads its support's normal, and a
    /// placement or subset passes its reader's need on to its support.
    fn evaluate<'ir>(
        admission: admission::EvaluationAdmission<'_, '_>,
        index: &crate::index::ModelIndex<'ir>,
        surface_id: &crate::ids::SurfaceId,
        u: f64,
        v: f64,
        normal: bool,
        selected: Option<&crate::index::SurfaceLookup<'ir>>,
    ) -> Option<SurfaceEvaluation> {
        let depth_guard = match ModelEvaluationDepthGuard::enter(admission) {
            Ok(guard) => guard,
            Err(limit) => return Some(refused(limit)),
        };
        if let Err(failure) = admission.model_step::<()>() {
            return failure.refusal().map(refused);
        }
        let surface = match super::selected_surface(admission, index, surface_id, selected) {
            Ok(Some(surface)) => surface,
            Ok(None) => return None,
            Err(limit) => return Some(refused(limit)),
        };
        if !depth_guard.bind(
            ModelEvaluationIdentity::Surface(std::ptr::from_ref(surface)),
            admission,
        ) {
            return None;
        }
        let procedural =
            match super::selected_procedural_surface(admission, index, surface_id, selected) {
                Ok(value) => value,
                Err(limit) => return Some(refused(limit)),
            };
        let carrier_interval =
            procedural.and_then(|procedural| record_u_interval(procedural.record_bounds()));
        let result = match procedural.map(crate::geometry::ProceduralSurface::definition) {
            Some(ProceduralSurfaceDefinition::Helix { construction })
                if surface.geometry.solved_cache().is_none() =>
            {
                jet_evaluation(super::helix_surface::surface_jet(construction, u, v))
            }
            Some(ProceduralSurfaceDefinition::AxisRevolution(definition_payload)) if normal => {
                jet_evaluation(model_axis_revolution_jet(
                    admission,
                    index,
                    definition_payload.directrix(),
                    definition_payload.axis_origin().get(),
                    definition_payload.axis_direction(),
                    u,
                    v,
                ))
            }
            Some(ProceduralSurfaceDefinition::AxisRevolution(definition_payload)) => {
                point_evaluation(model_axis_revolution_point(
                    admission,
                    index,
                    definition_payload.directrix(),
                    definition_payload.axis_origin().get(),
                    definition_payload.axis_direction(),
                    u,
                    v,
                ))
            }
            Some(ProceduralSurfaceDefinition::Extrusion(definition_payload)) => {
                point_evaluation(model_native_extrusion_point(
                    admission,
                    index,
                    definition_payload,
                    carrier_interval,
                    u,
                    v,
                ))
            }
            Some(ProceduralSurfaceDefinition::LinearSweep(definition_payload)) => {
                if normal {
                    jet_evaluation(model_linear_sweep_jet(
                        admission,
                        index,
                        definition_payload,
                        u,
                        v,
                    ))
                } else {
                    point_evaluation(model_linear_sweep_point(
                        admission,
                        index,
                        definition_payload,
                        u,
                        v,
                    ))
                }
            }
            Some(ProceduralSurfaceDefinition::Revolution(definition_payload)) => {
                point_evaluation(model_native_revolution_point(
                    admission,
                    index,
                    definition_payload,
                    carrier_interval,
                    u,
                    v,
                ))
            }
            Some(ProceduralSurfaceDefinition::Ruled { first, second, .. }) => point_evaluation(
                model_ruled_surface_jet(admission, index, first, second, u, v).map(|jet| jet.point),
            ),
            Some(ProceduralSurfaceDefinition::Sum(definition_payload)) => point_evaluation(
                model_sum_surface_jet(admission, index, definition_payload, u, v)
                    .map(|jet| jet.point),
            ),
            Some(ProceduralSurfaceDefinition::Sweep(definition_payload)) => {
                if let Some(construction) = definition_payload.native() {
                    let profile = definition_payload.profile();
                    let spine = definition_payload.spine();

                    match cacheless_law_sweep_point(
                        admission,
                        index,
                        profile,
                        spine,
                        construction,
                        u,
                        v,
                    ) {
                        Err(EvaluationFailure::ResourceLimit(limit)) => Some(refused(limit)),
                        Err(EvaluationFailure::WorkExhausted) => {
                            Some(refused(EvaluationRefusal::WorkExhausted))
                        }
                        Ok(point) => Some(SurfaceEvaluation {
                            point: evaluated(point),
                            oriented_normal: Err(EvaluationFailure::NoValue),
                            refusal: None,
                        }),
                        Err(failure) => cache_fallback(
                            failure,
                            sweep_has_current_cache(construction)
                                .then(|| {
                                    cache_for_reader(admission, &surface.geometry, u, v, normal)
                                })
                                .flatten(),
                        ),
                    }
                } else {
                    direct_evaluation(admission, &surface.geometry, u, v, normal)
                }
            }
            Some(ProceduralSurfaceDefinition::VariableBlend(definition_payload)) => {
                let construction = definition_payload.construction();

                match cacheless_variable_blend_point(admission, index, definition_payload, u, v) {
                    Err(EvaluationFailure::ResourceLimit(limit)) => Some(refused(limit)),
                    Err(EvaluationFailure::WorkExhausted) => {
                        Some(refused(EvaluationRefusal::WorkExhausted))
                    }
                    Ok(point) => Some(SurfaceEvaluation {
                        point: evaluated(point),
                        oriented_normal: Err(EvaluationFailure::NoValue),
                        refusal: None,
                    }),
                    Err(failure) => cache_fallback(
                        failure,
                        variable_blend_has_current_cache(construction)
                            .then(|| cache_for_reader(admission, &surface.geometry, u, v, normal))
                            .flatten(),
                    ),
                }
            }
            Some(ProceduralSurfaceDefinition::Blend(definition_payload)) => {
                if let Some(native) = definition_payload.native() {
                    match cacheless_constant_rolling_ball_section(
                        admission,
                        index,
                        definition_payload,
                        u,
                        v,
                    )
                    .and_then(|section| {
                        let point = super::minor_circular_arc_point(
                            section.center,
                            section.first.point(),
                            section.second.point(),
                            section.radius,
                            u,
                        )?;
                        Ok((section, point))
                    }) {
                        Err(EvaluationFailure::ResourceLimit(limit)) => Some(refused(limit)),
                        Err(EvaluationFailure::WorkExhausted) => {
                            Some(refused(EvaluationRefusal::WorkExhausted))
                        }
                        Ok((section, point)) => Some(SurfaceEvaluation {
                            point: evaluated(point),
                            oriented_normal: if normal {
                                constant_rolling_ball_first_order(&section, u)
                                    .map_err(|failure| failure.map(|_| ()))
                                    .and_then(|order| {
                                        let [du, dv] = order.first?;
                                        du.get()
                                            .cross(dv.get())
                                            .unit()
                                            .ok_or(EvaluationFailure::NoValue)
                                    })
                            } else {
                                Err(EvaluationFailure::NoValue)
                            },
                            refusal: None,
                        }),
                        Err(failure) => cache_fallback(
                            failure.map(|()| UNREACHED_POINT),
                            revision_surface_tail_has_current_cache(&native.cache)
                                .then(|| {
                                    cache_for_reader(admission, &surface.geometry, u, v, normal)
                                })
                                .flatten(),
                        ),
                    }
                } else if surface.geometry.solved().is_none() {
                    point_evaluation(spine_rolling_ball_point(
                        admission,
                        index,
                        definition_payload,
                        u,
                        v,
                    ))
                } else {
                    direct_evaluation(admission, &surface.geometry, u, v, normal)
                }
            }
            Some(definition @ ProceduralSurfaceDefinition::RollingBallJet(_)) => {
                point_evaluation(rolling_ball_jet_point(definition, u, v))
            }
            Some(ProceduralSurfaceDefinition::CurveBounded { support, .. }) => {
                evaluate(admission, index, support, u, v, normal, None)
            }
            Some(ProceduralSurfaceDefinition::Replica { source, transform }) => {
                let placed_normal = if normal {
                    let placed_normal = model_surface_jet_by_id(
                        admission,
                        index,
                        source,
                        u,
                        v,
                        PartialOrder::First,
                    )
                    .map_err(|failure| failure.map(|_| ()))
                    .and_then(|jet| {
                        let [du, dv] = placed_vectors(*transform, jet.first?)?;
                        du.get()
                            .cross(dv.get())
                            .unit()
                            .ok_or(EvaluationFailure::NoValue)
                    });
                    if let Some(refusal) = refusal_of(&placed_normal) {
                        return Some(refused(refusal));
                    }
                    placed_normal
                } else {
                    Err(EvaluationFailure::NoValue)
                };
                let mut evaluation = evaluate(
                    admission,
                    index,
                    source,
                    u,
                    v,
                    normal && placed_normal.is_err(),
                    None,
                )?;
                if evaluation.refusal.is_some() {
                    return Some(evaluation);
                }
                if normal {
                    evaluation.oriented_normal = placed_normal.or_else(|placed_failure| {
                        evaluation
                            .oriented_normal
                            .and_then(|normal| {
                                transform
                                    .apply_normal(normal)
                                    .ok_or(EvaluationFailure::NonFinite(()))
                            })
                            .and_then(|normal| {
                                Ok(scale_vector(
                                    *normal.as_raw(),
                                    transform.orientation().ok_or(EvaluationFailure::NoValue)?,
                                ))
                            })
                            .map_err(|evaluation_failure| match placed_failure {
                                EvaluationFailure::NonFinite(()) => placed_failure,
                                EvaluationFailure::NoValue => evaluation_failure,
                                EvaluationFailure::WorkExhausted => {
                                    EvaluationFailure::WorkExhausted
                                }
                                EvaluationFailure::ResourceLimit(limit) => {
                                    EvaluationFailure::ResourceLimit(limit)
                                }
                            })
                    });
                }
                evaluation.point = match evaluation.point {
                    Ok(point) => transform.apply_point_reaching(point.get()),
                    // The placement of a point outside the finite range stays
                    // outside it, whatever point the placement reaches.
                    Err(point) => Err(placed_reach(*transform, point)),
                };
                Some(evaluation)
            }
            Some(ProceduralSurfaceDefinition::Subset(definition_payload)) => {
                let support = definition_payload.support();
                let parameter_ranges = definition_payload.parameter_ranges().map(
                    crate::geometry::procedural_curves::DirectedParameterRange::finite_endpoints,
                );
                let u_sense = definition_payload.u_sense();
                let v_sense = definition_payload.v_sense();
                {
                    let (support_u, support_v, u_derivative, v_derivative) =
                        subset_support_parameters_with_derivatives(
                            u,
                            v,
                            parameter_ranges,
                            *u_sense,
                            *v_sense,
                        )?;
                    let mut evaluation = evaluate(
                        admission, index, support, support_u, support_v, normal, None,
                    )?;
                    if u_derivative * v_derivative < 0.0 {
                        evaluation.oriented_normal = evaluation
                            .oriented_normal
                            .map(|normal| scale_vector(normal, -1.0));
                    }
                    Some(evaluation)
                }
            }
            Some(ProceduralSurfaceDefinition::ParallelOffset(definition_payload)) => {
                let support = definition_payload.support();
                let distance = definition_payload.distance();
                {
                    let support = evaluate(admission, index, support, u, v, true, None)?;
                    if support.refusal.is_some() {
                        return Some(support);
                    }
                    match support.oriented_normal {
                        Ok(normal) => Some(SurfaceEvaluation {
                            point: evaluated(offset(
                                reached(support.point),
                                &[(distance.get(), normal)],
                            )),
                            oriented_normal: Ok(normal),
                            refusal: None,
                        }),
                        Err(failure) => offset_without_normal(&support, failure),
                    }
                }
            }
            Some(ProceduralSurfaceDefinition::Offset(definition_payload)) => {
                let support = definition_payload.support();
                let distance = definition_payload.distance();
                {
                    let support = evaluate(admission, index, support, u, v, true, None)?;
                    if distance.get() == 0.0 || support.refusal.is_some() {
                        return Some(support);
                    }
                    match support.oriented_normal {
                        Ok(normal) => Some(SurfaceEvaluation {
                            point: evaluated(offset(
                                reached(support.point),
                                &[(distance.get(), normal)],
                            )),
                            oriented_normal: Ok(normal),
                            refusal: None,
                        }),
                        Err(failure) => offset_without_normal(&support, failure),
                    }
                }
            }
            _ if procedural.is_some() => {
                // A non-finite point enters the evaluation as a finite one
                // does.
                point_evaluation(model_surface_point(
                    admission,
                    index,
                    &surface.geometry,
                    u,
                    v,
                ))
            }
            _ => direct_evaluation(admission, &surface.geometry, u, v, normal),
        };
        result.map(|evaluation| {
            let refusal = evaluation
                .refusal
                .or_else(|| refusal_of(&evaluation.oriented_normal));
            refusal.map_or(evaluation, refused)
        })
    }

    let evaluation = evaluate(admission, index, surface, u, v, false, selected)
        .ok_or(EvaluationFailure::NoValue)?;
    if let Some(refusal) = evaluation.refusal {
        return Err(refusal.into());
    }
    evaluation.point.map_err(EvaluationFailure::NonFinite)
}

#[cfg(test)]
mod tests;
