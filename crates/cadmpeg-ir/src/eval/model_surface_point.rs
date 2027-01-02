// SPDX-License-Identifier: Apache-2.0
//! The carrier walk of a model surface: its point and partials from the
//! construction that defines it, or from its solved geometry.

use super::admission::{EvaluationAdmission, EvaluationRefusal};
use super::spine_rolling_ball::{spine_rolling_ball_first_order, spine_rolling_ball_point};
use super::{
    admit_derivative, admit_lanes, admit_point, cacheless_circular_variable_blend_first_order,
    cacheless_circular_variable_blend_point, cacheless_constant_rolling_ball_first_order,
    cacheless_constant_rolling_ball_point, cacheless_law_sweep_first_order,
    cacheless_law_sweep_point, cacheless_ruled_variable_blend_first_order,
    cacheless_ruled_variable_blend_point, either_cross_section, helix_surface,
    model_axis_revolution_jet, model_axis_revolution_point, model_linear_sweep_jet,
    model_linear_sweep_point, model_native_extrusion_jet, model_native_extrusion_point,
    model_native_revolution_jet, model_native_revolution_point, model_ruled_surface_jet,
    model_sum_surface_jet, offset, placed_jet, placed_reach, refusal_of,
    revision_surface_tail_has_current_cache, rolling_ball_jet_point, surface_first_order_solved,
    surface_jet_solved, sweep_has_current_cache, unit_cross_direction, unit_vector_derivative_with,
    variable_blend_has_current_cache, vector_sum, vertex_blend, EvaluationFailure,
    ModelEvaluationDepthGuard, ModelEvaluationIdentity, SurfaceFirstOrder, SurfaceJet,
    UNREACHED_POINT,
};
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::surface_payloads::SubsetSurfaceConstruction;
use crate::geometry::{ProceduralSurface, SolvedSurfaceGeometry, SurfaceGeometry};
use crate::ids::SurfaceId;
use crate::index::{ModelIndex, SurfaceLookup};
use crate::math::{Point3, Vector3};
use crate::scalar::DirectedParameterRange;
use crate::scalar::FiniteReal;
use crate::scalar::{FinitePoint3, FiniteVector3};

type JetResult = Result<SurfaceJet, EvaluationFailure<Point3>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SurfaceOrder {
    Point,
    First,
    Second,
}

const OFFSET_REPLICA_DEVIATION: f64 = 1.0e-9;

#[derive(Clone, Copy)]
struct SupportOrder {
    order: SurfaceOrder,
    offset: bool,
}

impl SupportOrder {
    fn of(order: SurfaceOrder) -> Self {
        Self {
            order,
            offset: false,
        }
    }

    fn below_offset(self) -> Self {
        Self {
            order: match self.order {
                order if self.offset => order,
                SurfaceOrder::Point => SurfaceOrder::First,
                SurfaceOrder::First | SurfaceOrder::Second => SurfaceOrder::Second,
            },
            offset: true,
        }
    }
}

impl SurfaceJet {
    pub(super) fn at(point: FinitePoint3) -> Self {
        Self {
            point,
            first: Err(EvaluationFailure::NoValue),
            second: Err(EvaluationFailure::NoValue),
        }
    }

    fn completes(&self, order: SurfaceOrder) -> Result<bool, EvaluationRefusal> {
        match refusal_of(&self.first).or_else(|| refusal_of(&self.second)) {
            Some(refusal) => Err(refusal),
            None => Ok(match order {
                SurfaceOrder::Point => true,
                SurfaceOrder::First => self.first.is_ok(),
                SurfaceOrder::Second => self.first.is_ok() && self.second.is_ok(),
            }),
        }
    }
}

pub(super) fn model_surface_jet<'ir, const PLAIN: bool>(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'ir>,
    surface: &SurfaceId,
    u: f64,
    v: f64,
    order: SurfaceOrder,
    selected: Option<&SurfaceLookup<'ir>>,
) -> JetResult {
    let order = SupportOrder::of(order);
    surface_mapping::<PLAIN>(admission, index, surface, [u, v], order, selected)?.jet::<PLAIN>()
}

pub(super) struct SurfaceWithBase {
    pub(super) surface: SurfaceFirstOrder,
    pub(super) base: SurfaceJet,
}

pub(super) fn model_surface_with_base(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    surface: &SurfaceId,
    [u, v]: [f64; 2],
) -> Result<SurfaceWithBase, EvaluationFailure<Point3>> {
    let order = SupportOrder::of(SurfaceOrder::Second);
    let mapping = surface_mapping::<false>(admission, index, surface, [u, v], order, None)?;
    Ok(SurfaceWithBase {
        surface: mapping.jet::<false>()?.first_order(),
        base: mapping.in_own_parameters(mapping.base),
    })
}

pub(super) fn model_carrier_point(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    geometry: &SurfaceGeometry,
    u: f64,
    v: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    let _depth =
        ModelEvaluationDepthGuard::enter(admission).map_err(EvaluationFailure::ResourceLimit)?;
    let construction = match geometry {
        SurfaceGeometry::Procedural {
            construction,
            cache: None | Some(SolvedSurfaceGeometry::Unknown { .. }),
        } => construction,
        SurfaceGeometry::Procedural { .. } | SurfaceGeometry::Solved(_) => {
            return super::decode::surface_point(admission, geometry, u, v)
        }
    };
    let procedural = index
        .procedural_surface_construction(construction.as_str(), admission)
        .map_err(EvaluationFailure::from)?
        .ok_or(EvaluationFailure::NoValue)?;
    let order = SupportOrder::of(SurfaceOrder::Point);
    construction_mapping::<false>(admission, index, procedural, geometry, [u, v], order)?
        .jet::<false>()
        .map(|jet| jet.point)
}

#[derive(Clone, Copy)]
struct SurfaceMapping {
    base: SurfaceJet,
    offset_distance: f64,
    reversed: [bool; 2],
    normal_reversed: bool,
}

impl SurfaceMapping {
    fn direct(base: SurfaceJet) -> Self {
        Self {
            base,
            offset_distance: 0.0,
            reversed: [false, false],
            normal_reversed: false,
        }
    }

    fn offset(self, distance: f64) -> Self {
        let distance = if self.normal_reversed {
            -distance
        } else {
            distance
        };
        Self {
            offset_distance: self.offset_distance + distance,
            ..self
        }
    }

    fn offset_base<const PLAIN: bool>(&self) -> JetResult {
        if self.offset_distance == 0.0 {
            Ok(self.base)
        } else {
            offset_surface_jet::<PLAIN>(self.base, self.offset_distance)
        }
    }

    fn jet<const PLAIN: bool>(&self) -> JetResult {
        self.offset_base::<PLAIN>()
            .map(|jet| self.in_own_parameters(jet))
    }

    fn in_own_parameters(&self, jet: SurfaceJet) -> SurfaceJet {
        let [u_reversed, v_reversed] = self.reversed;
        let directed = |vector: FiniteVector3, reversed: bool| {
            if reversed {
                vector.negated()
            } else {
                vector
            }
        };
        SurfaceJet {
            point: jet.point,
            first: jet
                .first
                .map(|[du, dv]| [directed(du, u_reversed), directed(dv, v_reversed)]),
            second: jet
                .second
                .map(|[duu, duv, dvv]| [duu, directed(duv, u_reversed != v_reversed), dvv]),
        }
    }
}

fn surface_mapping<'ir, const PLAIN: bool>(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'ir>,
    surface: &SurfaceId,
    uv: [f64; 2],
    order: SupportOrder,
    selected: Option<&SurfaceLookup<'ir>>,
) -> Result<SurfaceMapping, EvaluationFailure<Point3>> {
    let depth_guard =
        ModelEvaluationDepthGuard::enter(admission).map_err(EvaluationFailure::ResourceLimit)?;
    admission.model_step()?;
    let carrier = match selected {
        Some(selected) => selected.surface(&admission).map(Some),
        None => index.surfaces(surface.as_str(), admission),
    }
    .map_err(EvaluationFailure::from)?
    .ok_or(EvaluationFailure::NoValue)?;
    if !depth_guard.bind(
        ModelEvaluationIdentity::Surface(std::ptr::from_ref(carrier)),
        admission,
    ) {
        return Err(EvaluationFailure::NoValue);
    }
    match match selected {
        Some(selected) => selected.procedural(&admission),
        None => index.procedural_surface_for_surface(surface.as_str(), admission),
    }
    .map_err(EvaluationFailure::from)?
    {
        Some(procedural) => construction_mapping::<PLAIN>(
            admission,
            index,
            procedural,
            &carrier.geometry,
            uv,
            order,
        ),
        None => solved_mapping(admission, &carrier.geometry, uv, order.order),
    }
}

fn solved_mapping(
    admission: EvaluationAdmission<'_, '_>,
    geometry: &SurfaceGeometry,
    uv: [f64; 2],
    order: SurfaceOrder,
) -> Result<SurfaceMapping, EvaluationFailure<Point3>> {
    let base = solved_jet(admission, geometry, uv, order)?;
    Ok(SurfaceMapping {
        normal_reversed: matches!(
            geometry.solved().map(SolvedSurfaceGeometry::unplaced),
            Some(SolvedSurfaceGeometry::Nurbs(nurbs)) if nurbs.normal_reversed()
        ),
        ..SurfaceMapping::direct(base)
    })
}

fn solved_jet(
    admission: EvaluationAdmission<'_, '_>,
    geometry: &SurfaceGeometry,
    [u, v]: [f64; 2],
    order: SurfaceOrder,
) -> JetResult {
    match order {
        SurfaceOrder::Point => {
            super::decode::surface_point(admission, geometry, u, v).map(SurfaceJet::at)
        }
        SurfaceOrder::First => super::decode::Scratch::evaluate_solved(
            admission,
            geometry.solved(),
            |scratch, geometry| surface_first_order_solved(scratch, geometry, u, v),
        )
        .map(SurfaceFirstOrder::without_second),
        SurfaceOrder::Second => super::decode::Scratch::evaluate_solved(
            admission,
            geometry.solved(),
            |scratch, geometry| surface_jet_solved(scratch, geometry, u, v),
        ),
    }
}

fn construction_mapping<const PLAIN: bool>(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    procedural: &ProceduralSurface,
    geometry: &SurfaceGeometry,
    uv: [f64; 2],
    order: SupportOrder,
) -> Result<SurfaceMapping, EvaluationFailure<Point3>> {
    let [u, v] = uv;
    let point_alone = order.order == SurfaceOrder::Point;
    let carrier_interval = procedural.directrix_carrier_interval();
    let at = |point: Result<FinitePoint3, EvaluationFailure<Point3>>| {
        point.map(|point| SurfaceMapping::direct(SurfaceJet::at(point)))
    };
    let construction_or_cache = |construction: JetResult, has_current_cache: bool| {
        let complete = |jet: &JetResult| match jet {
            Ok(jet) => jet.completes(order.order),
            Err(failure) => failure.refusal().map_or(Ok(false), Err),
        };
        if complete(&construction)? || !has_current_cache {
            return construction.map(SurfaceMapping::direct);
        }
        let cached = solved_mapping(admission, geometry, uv, order.order);
        if complete(&cached.map(|cached| cached.base))? {
            return cached;
        }
        match (construction, cached) {
            (Ok(jet), _) => Ok(SurfaceMapping::direct(jet)),
            (Err(EvaluationFailure::NoValue), cached) | (Err(_), cached @ Ok(_)) => cached,
            (Err(failure), Err(_)) => Err(failure),
        }
    };
    match procedural.definition() {
        ProceduralSurfaceDefinition::AxisRevolution(payload) => {
            let (directrix, origin) = (payload.directrix(), payload.axis_origin().get());
            let axis = payload.axis_direction();
            if point_alone {
                return at(model_axis_revolution_point(
                    admission, index, directrix, origin, axis, u, v,
                ));
            }
            model_axis_revolution_jet(admission, index, directrix, origin, axis, u, v)
                .map(SurfaceMapping::direct)
        }
        ProceduralSurfaceDefinition::Extrusion(payload) => {
            if point_alone {
                return at(model_native_extrusion_point(
                    admission,
                    index,
                    payload,
                    carrier_interval,
                    u,
                    v,
                ));
            }
            model_native_extrusion_jet(admission, index, payload, carrier_interval, u, v)
                .map(SurfaceMapping::direct)
        }
        ProceduralSurfaceDefinition::LinearSweep(payload) => {
            if point_alone {
                return at(model_linear_sweep_point(admission, index, payload, u, v));
            }
            model_linear_sweep_jet(admission, index, payload, u, v).map(SurfaceMapping::direct)
        }
        ProceduralSurfaceDefinition::Revolution(payload) => {
            if point_alone {
                return at(model_native_revolution_point(
                    admission,
                    index,
                    payload,
                    carrier_interval,
                    u,
                    v,
                ));
            }
            model_native_revolution_jet(admission, index, payload, carrier_interval, u, v)
                .map(SurfaceMapping::direct)
        }
        ProceduralSurfaceDefinition::Helix { construction }
            if matches!(
                geometry.solved(),
                None | Some(SolvedSurfaceGeometry::Unknown { .. })
            ) =>
        {
            helix_surface::surface_jet(construction, u, v).map(SurfaceMapping::direct)
        }
        ProceduralSurfaceDefinition::Ruled { first, second, .. } => {
            model_ruled_surface_jet(admission, index, first, second, u, v)
                .map(SurfaceMapping::direct)
        }
        ProceduralSurfaceDefinition::Sum(payload) => {
            model_sum_surface_jet(admission, index, payload, u, v).map(SurfaceMapping::direct)
        }
        ProceduralSurfaceDefinition::Sweep(payload) => {
            let Some(native) = payload.native().as_deref() else {
                return solved_mapping(admission, geometry, uv, order.order);
            };
            let (profile, spine) = (payload.profile(), payload.spine());
            let construction = if point_alone {
                cacheless_law_sweep_point(admission, index, profile, spine, native, u, v)
                    .and_then(admit_point)
                    .map(SurfaceJet::at)
            } else {
                cacheless_law_sweep_first_order(admission, index, profile, spine, native, u, v)
                    .map(SurfaceFirstOrder::without_second)
            };
            construction_or_cache(construction, sweep_has_current_cache(native))
        }
        ProceduralSurfaceDefinition::VariableBlend(payload) => {
            let construction = if point_alone {
                either_cross_section(
                    cacheless_ruled_variable_blend_point(admission, index, payload, u, v),
                    || cacheless_circular_variable_blend_point(admission, index, payload, u, v),
                )
                .map_err(|failure| failure.map(|()| UNREACHED_POINT))
                .and_then(admit_point)
                .map(SurfaceJet::at)
            } else {
                either_cross_section(
                    cacheless_ruled_variable_blend_first_order(admission, index, payload, u, v),
                    || {
                        cacheless_circular_variable_blend_first_order(
                            admission, index, payload, u, v,
                        )
                    },
                )
                .map(SurfaceFirstOrder::without_second)
            };
            construction_or_cache(
                construction,
                variable_blend_has_current_cache(payload.construction()),
            )
        }
        ProceduralSurfaceDefinition::Blend(payload) => {
            let Some(native) = payload.native() else {
                return match geometry.solved() {
                    None | Some(SolvedSurfaceGeometry::Unknown { .. }) if point_alone => {
                        at(spine_rolling_ball_point(admission, index, payload, u, v))
                    }
                    None | Some(SolvedSurfaceGeometry::Unknown { .. }) => {
                        spine_rolling_ball_first_order(admission, index, payload, u, v)
                            .map(|surface| SurfaceMapping::direct(surface.without_second()))
                    }
                    _ => solved_mapping(admission, geometry, uv, order.order),
                };
            };
            let construction = if point_alone {
                cacheless_constant_rolling_ball_point(admission, index, payload, u, v)
                    .map_err(|failure| failure.map(|()| UNREACHED_POINT))
                    .and_then(admit_point)
                    .map(SurfaceJet::at)
            } else {
                cacheless_constant_rolling_ball_first_order(admission, index, payload, u, v)
                    .map(SurfaceFirstOrder::without_second)
            };
            construction_or_cache(
                construction,
                revision_surface_tail_has_current_cache(&native.cache),
            )
        }
        ProceduralSurfaceDefinition::VertexBlend(payload)
            if matches!(
                geometry.solved(),
                None | Some(SolvedSurfaceGeometry::Unknown { .. })
            ) =>
        {
            let jet = if point_alone {
                vertex_blend::surface_point(admission, index, payload, u, v).map(SurfaceJet::at)
            } else {
                vertex_blend::surface_first_order(admission, index, payload, u, v)
                    .map(SurfaceFirstOrder::without_second)
            };
            jet.map(SurfaceMapping::direct)
        }
        definition @ ProceduralSurfaceDefinition::RollingBallJet(_) if point_alone => {
            at(rolling_ball_jet_point(definition, u, v))
        }
        ProceduralSurfaceDefinition::CurveBounded { support, .. } => {
            surface_mapping::<PLAIN>(admission, index, support, uv, order, None)
        }
        ProceduralSurfaceDefinition::Replica { source, transform } => {
            let order = SupportOrder::of(order.order);
            let source = surface_mapping::<PLAIN>(admission, index, source, uv, order, None)
                .map_err(|failure| failure.map(|point| placed_reach(*transform, point)))?;
            if let Some(map) = transform.similarity(OFFSET_REPLICA_DEVIATION) {
                let side = if map.mirrored { -1.0 } else { 1.0 };
                return Ok(SurfaceMapping {
                    base: placed_jet(*transform, Ok(source.base))?,
                    offset_distance: side * map.scale.get() * source.offset_distance,
                    ..source
                });
            }
            Ok(SurfaceMapping {
                base: placed_jet(*transform, source.offset_base::<PLAIN>())?,
                offset_distance: 0.0,
                ..source
            })
        }
        ProceduralSurfaceDefinition::Subset(payload) => {
            let [u_range, v_range] = payload
                .parameter_ranges()
                .map(crate::scalar::DirectedParameterRange::finite_endpoints);
            let (support_u, u_reversed) = subset_parameter(u_range, u, *payload.u_sense())
                .ok_or(EvaluationFailure::NoValue)?;
            let (support_v, v_reversed) = subset_parameter(v_range, v, *payload.v_sense())
                .ok_or(EvaluationFailure::NoValue)?;
            let support = surface_mapping::<PLAIN>(
                admission,
                index,
                payload.support(),
                [support_u, support_v],
                order,
                None,
            )?;
            Ok(SurfaceMapping {
                reversed: [
                    support.reversed[0] != u_reversed,
                    support.reversed[1] != v_reversed,
                ],
                normal_reversed: support.normal_reversed != (u_reversed != v_reversed),
                ..support
            })
        }
        definition => {
            let Some((support, distance)) = definition.uniform_offset() else {
                return solved_mapping(admission, geometry, uv, order.order);
            };
            let distance = distance.get();
            if distance == 0.0 {
                return surface_mapping::<PLAIN>(admission, index, support, uv, order, None);
            }
            surface_mapping::<PLAIN>(admission, index, support, uv, order.below_offset(), None)
                .map(|support| support.offset(distance))
                .map_err(|failure| failure.map(|_| UNREACHED_POINT))
        }
    }
}

pub fn subset_intervals(subset: &SubsetSurfaceConstruction) -> Option<[[[f64; 2]; 2]; 2]> {
    let interval = |range: DirectedParameterRange, sense| {
        let range = range.finite_endpoints();
        let [start, end] = range.map(FiniteReal::get);
        let span = (end - start).abs();
        let (last, _) = subset_parameter(range, span, sense)?;
        Some([[0.0, span], [start, last]])
    };
    let [u, v] = subset.parameter_ranges();
    Some([
        interval(u, *subset.u_sense())?,
        interval(v, *subset.v_sense())?,
    ])
}

fn subset_parameter(
    range: [FiniteReal; 2],
    parameter: f64,
    sense: Option<bool>,
) -> Option<(f64, bool)> {
    let [start, end] = range.map(FiniteReal::get);
    let span = (end - start).abs();
    if !parameter.is_finite() || parameter < 0.0 || parameter > span {
        return None;
    }
    let agrees = sense.unwrap_or(end >= start);
    let derivative = if agrees { 1.0 } else { -1.0 };
    Some((start + derivative * parameter, !agrees))
}

pub(super) fn offset_surface_jet<const PLAIN: bool>(base: SurfaceJet, distance: f64) -> JetResult {
    let unreached = |failure: EvaluationFailure<()>| failure.map(|()| UNREACHED_POINT);
    if !distance.is_finite() {
        return Err(EvaluationFailure::NonFinite(UNREACHED_POINT));
    }
    let [finite_du, finite_dv] = base.first.map_err(unreached)?;
    let (du, dv) = (finite_du.get(), finite_dv.get());
    let cross = du.cross(dv);
    let magnitude = cross.norm();
    let formed = magnitude.is_finite() && magnitude > 0.0;
    let unit_frame = formed
        .then(|| FiniteVector3::new(cross))
        .flatten()
        .and_then(|finite_cross| {
            let (normal, cubed_length) = finite_cross.unit_with_cubed_length()?;
            Some((finite_cross, normal, cubed_length))
        });
    let normal = match unit_frame {
        Some((_, normal, _)) => normal,
        None => unit_cross_direction(finite_du, finite_dv).map_err(unreached)?,
    };
    let point = admit_point(offset(base.point.get(), &[(distance, normal)]))?;
    let first = base.second.and_then(|second| {
        let (finite_cross, _, cubed_length) = unit_frame.ok_or(EvaluationFailure::NonFinite(()))?;
        let [duu, duv, dvv] = FiniteVector3::raw_array(second);
        let lane = |base_tangent: Vector3,
                    derivative: Vector3|
         -> Result<Vector3, EvaluationFailure<()>> {
            let admitted = admit_derivative(derivative);
            let normal_d =
                unit_vector_derivative_with::<PLAIN>(finite_cross, cubed_length, admitted)?;
            let scaled = Vector3::new(
                distance * normal_d.x,
                distance * normal_d.y,
                distance * normal_d.z,
            );
            let mut result = Vector3::new(
                base_tangent.x + scaled.x,
                base_tangent.y + scaled.y,
                base_tangent.z + scaled.z,
            );
            if PLAIN {
                let cancels = [
                    (base_tangent.x, scaled.x, result.x),
                    (base_tangent.y, scaled.y, result.y),
                    (base_tangent.z, scaled.z, result.z),
                ]
                .into_iter()
                .any(|(a, b, sum)| {
                    let mag = a.abs() + b.abs();
                    mag > 0.0 && sum.abs() < 0.5 * mag
                });
                if cancels {
                    let exact_d =
                        unit_vector_derivative_with::<false>(finite_cross, cubed_length, admitted)?;
                    result = Vector3::new(
                        base_tangent.x + distance * exact_d.x,
                        base_tangent.y + distance * exact_d.y,
                        base_tangent.z + distance * exact_d.z,
                    );
                }
            }
            Ok(result)
        };
        let du_offset = lane(
            du,
            vector_sum(&[(1.0, duu.cross(dv)), (1.0, du.cross(duv))]),
        )?;
        let dv_offset = lane(
            dv,
            vector_sum(&[(1.0, duv.cross(dv)), (1.0, du.cross(dvv))]),
        )?;
        admit_lanes([du_offset, dv_offset])
    });
    Ok(SurfaceJet {
        point,
        first,
        second: Err(EvaluationFailure::NoValue),
    })
}

#[cfg(test)]
mod tests;
