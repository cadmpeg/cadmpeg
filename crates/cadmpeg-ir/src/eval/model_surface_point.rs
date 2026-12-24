// SPDX-License-Identifier: Apache-2.0
//! The carrier walk of a model surface: its point and partials from the
//! construction that defines it, or from its solved geometry.

use super::admission::{EvaluationAdmission, EvaluationRefusal};
use super::spine_rolling_ball::spine_rolling_ball_point;
use super::{
    admit_lanes, admit_point, cacheless_constant_rolling_ball_first_order,
    cacheless_constant_rolling_ball_point, cacheless_law_sweep_first_order,
    cacheless_law_sweep_point, cacheless_variable_blend_first_order,
    cacheless_variable_blend_point, helix_surface, model_axis_revolution_jet,
    model_axis_revolution_point, model_linear_sweep_jet, model_linear_sweep_point,
    model_native_extrusion_jet, model_native_extrusion_point, model_native_revolution_jet,
    model_native_revolution_point, model_ruled_surface_jet, model_sum_surface_jet, offset,
    placed_jet, placed_reach, refusal_of, revision_surface_tail_has_current_cache,
    rolling_ball_jet_point, surface_first_order, surface_jet, sweep_has_current_cache,
    unit_cross_direction, variable_blend_has_current_cache, vector_sum, EvaluationFailure,
    ModelEvaluationDepthGuard, ModelEvaluationIdentity, SurfaceFirstOrder, SurfaceJet,
    UNREACHED_POINT,
};
use crate::geometry::procedural_curves::DirectedParameterRange;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::surface_payloads::SubsetSurfaceConstruction;
use crate::geometry::{ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use crate::ids::SurfaceId;
use crate::index::{ModelIndex, SurfaceLookup};
use crate::math::{Point3, Vector3};
use crate::scalar::FiniteReal;
use crate::units::{FinitePoint3, FiniteVector3};

type JetResult = Result<SurfaceJet, EvaluationFailure<Point3>>;

/// The highest partial order a reader takes of a surface. An order above it
/// is not evaluated where the surface can leave it out, and reads as having
/// no value.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SurfaceOrder {
    Point,
    First,
    Second,
}

/// The deviation from a similarity up to which a replica keeps the offset of its
/// source an offset.
const OFFSET_REPLICA_DEVIATION: f64 = 1.0e-9;

/// The orders a walk evaluates of a direct support.
#[derive(Clone, Copy)]
struct SupportOrder {
    order: SurfaceOrder,
    /// Whether `order` already holds the order an offset reads above its
    /// own. Offsets that follow one another add up to one offset, so only
    /// the first raises the order.
    offset: bool,
}

impl SupportOrder {
    fn of(order: SurfaceOrder) -> Self {
        Self {
            order,
            offset: false,
        }
    }

    /// An offset's point reads its support's first partials, and its first
    /// partials read the support's second.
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
    /// The jet of an evaluation that formed its point alone.
    fn at(point: FinitePoint3) -> Self {
        Self {
            point,
            first: Err(EvaluationFailure::NoValue),
            second: Err(EvaluationFailure::NoValue),
        }
    }

    /// Whether the jet has each partial up to `order`, or the refusal that
    /// ended one.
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

/// The point of an arena surface with its partials up to `order`, each order
/// with its own outcome, or why the point has none.
pub(super) fn model_surface_jet<'ir>(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'ir>,
    surface: &SurfaceId,
    u: f64,
    v: f64,
    order: SurfaceOrder,
    selected: Option<&SurfaceLookup<'ir>>,
) -> JetResult {
    let order = SupportOrder::of(order);
    surface_mapping(admission, index, surface, [u, v], order, selected)?.jet()
}

/// An arena surface at one place, with the surface that it is an offset of.
pub(super) struct SurfaceWithBase {
    /// The point of the surface with its first partials.
    pub(super) surface: SurfaceFirstOrder,
    /// The jet of the surface without its offset, in the same parameters. The
    /// two have one unit normal at each place, up to its sign.
    pub(super) base: SurfaceJet,
}

/// The point of an arena surface and the jet that states how its unit normal
/// turns, or why the point has none.
pub(super) fn model_surface_with_base(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    surface: &SurfaceId,
    [u, v]: [f64; 2],
) -> Result<SurfaceWithBase, EvaluationFailure<Point3>> {
    let order = SupportOrder::of(SurfaceOrder::Second);
    let mapping = surface_mapping(admission, index, surface, [u, v], order, None)?;
    Ok(SurfaceWithBase {
        surface: mapping.jet()?.first_order(),
        base: mapping.in_own_parameters(mapping.base),
    })
}

/// The point of a surface carrier: its solved geometry where it states one,
/// otherwise its construction's point.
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
    construction_mapping(admission, index, procedural, geometry, [u, v], order)?
        .jet()
        .map(|jet| jet.point)
}

/// A surface's walk to the carrier that its offsets start from: that
/// carrier's jet at the mapped coordinates, the offset from it, and the
/// directions the mapping reverses.
#[derive(Clone, Copy)]
struct SurfaceMapping {
    base: SurfaceJet,
    /// Signed distance from `base` to the evaluated surface along the cross
    /// product of the first partials of `base`.
    offset_distance: f64,
    /// Whether the `u` and `v` of `base` run against the evaluated `u` and
    /// `v`.
    reversed: [bool; 2],
    /// Whether the oriented normal of the evaluated surface runs against the
    /// cross product of the first partials of `base`.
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

    /// The offset of the evaluated surface by `distance` along its oriented
    /// normal.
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

    /// The jet that the offset reaches from `base`, in the parameters of
    /// `base`.
    fn offset_base(&self) -> JetResult {
        if self.offset_distance == 0.0 {
            Ok(self.base)
        } else {
            offset_surface_jet(self.base, self.offset_distance)
        }
    }

    /// The jet of the evaluated surface in its own parameters.
    fn jet(&self) -> JetResult {
        self.offset_base().map(|jet| self.in_own_parameters(jet))
    }

    /// `jet`, stated in the parameters of `base`, in those of the evaluated
    /// surface.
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

/// The walk of an arena surface at `uv`, or why its point has none.
fn surface_mapping<'ir>(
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
    let carrier = selected_surface(admission, index, surface, selected)
        .map_err(EvaluationFailure::from)?
        .ok_or(EvaluationFailure::NoValue)?;
    if !depth_guard.bind(
        ModelEvaluationIdentity::Surface(std::ptr::from_ref(carrier)),
        admission,
    ) {
        return Err(EvaluationFailure::NoValue);
    }
    match selected_procedural_surface(admission, index, surface, selected)
        .map_err(EvaluationFailure::from)?
    {
        Some(procedural) => {
            construction_mapping(admission, index, procedural, &carrier.geometry, uv, order)
        }
        None => solved_mapping(admission, &carrier.geometry, uv, order.order),
    }
}

fn selected_surface<'ir>(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'ir>,
    id: &SurfaceId,
    selected: Option<&SurfaceLookup<'ir>>,
) -> Result<Option<&'ir Surface>, EvaluationRefusal> {
    match selected {
        Some(selected) => selected.surface(&admission).map(Some),
        None => index.surfaces(id.as_str(), admission),
    }
}

fn selected_procedural_surface<'ir>(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'ir>,
    id: &SurfaceId,
    selected: Option<&SurfaceLookup<'ir>>,
) -> Result<Option<&'ir ProceduralSurface>, EvaluationRefusal> {
    match selected {
        Some(selected) => selected.procedural(&admission),
        None => index.procedural_surface_for_surface(id.as_str(), admission),
    }
}

/// The walk that ends at a carrier's solved geometry, whose oriented normal
/// a NURBS surface can state against the cross product of its partials. A
/// placed carrier keeps that relation to its own partials, also in a mirror.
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
        SurfaceOrder::First => {
            surface_first_order(admission, geometry, u, v).map(SurfaceFirstOrder::without_second)
        }
        SurfaceOrder::Second => surface_jet(admission, geometry, u, v),
    }
}

/// The walk of the carrier `geometry` that `procedural` constructs.
fn construction_mapping(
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
    // Stated by its construction, or by its cache where that is current.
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
                cacheless_variable_blend_point(admission, index, payload, u, v)
                    .and_then(admit_point)
                    .map(SurfaceJet::at)
            } else {
                cacheless_variable_blend_first_order(admission, index, payload, u, v)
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
        definition @ ProceduralSurfaceDefinition::RollingBallJet(_) if point_alone => {
            at(rolling_ball_jet_point(definition, u, v))
        }
        ProceduralSurfaceDefinition::CurveBounded { support, .. } => {
            surface_mapping(admission, index, support, uv, order, None)
        }
        ProceduralSurfaceDefinition::Replica { source, transform } => {
            // A placed surface keeps the parameters of its source, and its
            // oriented normal is that of its own partials, also in a mirror.
            let order = SupportOrder::of(order.order);
            let source = surface_mapping(admission, index, source, uv, order, None)
                .map_err(|failure| failure.map(|point| placed_reach(*transform, point)))?;
            // The image of an offset under a similarity is the offset of the image,
            // so an offset of the replica adds to it and has its normal.
            if let Some(map) = transform.similarity(OFFSET_REPLICA_DEVIATION) {
                let side = if map.mirrored { -1.0 } else { 1.0 };
                return Ok(SurfaceMapping {
                    base: placed_jet(*transform, Ok(source.base))?,
                    offset_distance: side * map.scale.get() * source.offset_distance,
                    ..source
                });
            }
            Ok(SurfaceMapping {
                base: placed_jet(*transform, source.offset_base())?,
                offset_distance: 0.0,
                ..source
            })
        }
        ProceduralSurfaceDefinition::Subset(payload) => {
            let [u_range, v_range] = payload
                .parameter_ranges()
                .map(crate::geometry::procedural_curves::DirectedParameterRange::finite_endpoints);
            let (support_u, u_reversed) = subset_parameter(u_range, u, *payload.u_sense())
                .ok_or(EvaluationFailure::NoValue)?;
            let (support_v, v_reversed) = subset_parameter(v_range, v, *payload.v_sense())
                .ok_or(EvaluationFailure::NoValue)?;
            let support = surface_mapping(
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
                return surface_mapping(admission, index, support, uv, order, None);
            }
            // A support point outside the finite range reaches no offset
            // coordinate.
            surface_mapping(admission, index, support, uv, order.below_offset(), None)
                .map(|support| support.offset(distance))
                .map_err(|failure| failure.map(|_| UNREACHED_POINT))
        }
    }
}

/// For each parameter of `subset`, the interval from zero that it runs over and
/// the interval of its support parameter from the same end.
pub(crate) fn subset_intervals(subset: &SubsetSurfaceConstruction) -> Option<[[[f64; 2]; 2]; 2]> {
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

/// Map a subset parameter onto its support: the support parameter, and
/// whether it runs against the subset's. The range endpoints are finite and
/// distinct, so the span is not zero. A sense against the range direction
/// runs the support parameter away from the range, where it can leave the
/// finite range; the support evaluation then reports that evaluation.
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

/// The jet of the offset by `distance` along the unit normal of `base`, or
/// why its point has none. The offset point reads the base's first partials,
/// and its first partials read the base's second. A distance or normal
/// outside the finite range reaches no coordinate; a zero normal has no
/// direction. Where the cross product of finite partials leaves the finite
/// range, the point has a value and the first partials do not. The second
/// partials read the base's third, which no jet has, so they have no value.
pub(super) fn offset_surface_jet(base: SurfaceJet, distance: f64) -> JetResult {
    let unreached = |failure: EvaluationFailure<()>| failure.map(|()| UNREACHED_POINT);
    if !distance.is_finite() {
        return Err(EvaluationFailure::NonFinite(UNREACHED_POINT));
    }
    let [finite_du, finite_dv] = base.first.map_err(unreached)?;
    let (du, dv) = (finite_du.get(), finite_dv.get());
    let cross = du.cross(dv);
    let magnitude = cross.norm();
    let formed = magnitude.is_finite() && magnitude > 0.0;
    let normal = if formed {
        Vector3::new(
            cross.x / magnitude,
            cross.y / magnitude,
            cross.z / magnitude,
        )
    } else {
        unit_cross_direction(finite_du, finite_dv).map_err(unreached)?
    };
    let point = admit_point(offset(base.point.get(), &[(distance, normal)]))?;
    let unit_normal_derivative = |derivative: Vector3| {
        let normal_component =
            normal.x * derivative.x + normal.y * derivative.y + normal.z * derivative.z;
        Vector3::new(
            (derivative.x - normal_component * normal.x) / magnitude,
            (derivative.y - normal_component * normal.y) / magnitude,
            (derivative.z - normal_component * normal.z) / magnitude,
        )
    };
    let first = base.second.and_then(|second| {
        if !formed {
            return Err(EvaluationFailure::NonFinite(()));
        }
        let [duu, duv, dvv] = FiniteVector3::raw_array(second);
        let normal_u =
            unit_normal_derivative(vector_sum(&[(1.0, duu.cross(dv)), (1.0, du.cross(duv))]));
        let normal_v =
            unit_normal_derivative(vector_sum(&[(1.0, duv.cross(dv)), (1.0, du.cross(dvv))]));
        admit_lanes([
            Vector3::new(
                du.x + distance * normal_u.x,
                du.y + distance * normal_u.y,
                du.z + distance * normal_u.z,
            ),
            Vector3::new(
                dv.x + distance * normal_v.x,
                dv.y + distance * normal_v.y,
                dv.z + distance * normal_v.z,
            ),
        ])
    });
    Ok(SurfaceJet {
        point,
        first,
        second: Err(EvaluationFailure::NoValue),
    })
}

#[cfg(test)]
mod tests;
