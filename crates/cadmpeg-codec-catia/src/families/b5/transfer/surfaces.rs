// SPDX-License-Identifier: Apache-2.0
//! Surface-layer transfer: neutral surface lowering and the surface/procedural
//! emit pass.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId, UnknownId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use super::super::graph::{B5Graph, B5Profile, B5Surface};
use super::super::vecmath::{add, coordinates, scale};
use super::{point3, RevolutionPlan, SurfacePlan, SurfaceProcedure, TransferPlan};
use crate::assemble::cgm_source;

/// Direct geometry or a procedural surface construction.
pub(super) enum B5SurfaceCarrier<'a> {
    Analytic(SurfaceGeometry),
    Procedural(B5ProceduralSurface<'a>),
}

/// Surface constructions that require procedural lowering.
pub(super) enum B5ProceduralSurface<'a> {
    Unresolved,
    RollingBall {
        carrier_object_id: u32,
        definition: &'a ProceduralSurfaceDefinition,
    },
    Revolution {
        profile_curve: u32,
        axis_origin: FinitePoint3,
        axis_direction: UnitVector3,
        angular_scale: PositiveReal,
        bounds: [IncreasingParameterInterval; 2],
    },
}

/// Classify a surface into its direct geometry or procedural construction.
pub(super) fn surface_carrier(surface: &B5Surface) -> B5SurfaceCarrier<'_> {
    match surface {
        B5Surface::Plane { origin, frame, .. } => {
            B5SurfaceCarrier::Analytic(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::new(*origin, *frame),
            )))
        }
        B5Surface::Cylinder {
            origin,
            frame,
            radius,
            ..
        } => B5SurfaceCarrier::Analytic(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::new(*origin, *frame, *radius),
        ))),
        B5Surface::Cone { surface, .. } => surface.map_or(
            B5SurfaceCarrier::Procedural(B5ProceduralSurface::Unresolved),
            |surface| {
                B5SurfaceCarrier::Analytic(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                    surface,
                )))
            },
        ),
        B5Surface::Sphere {
            center,
            frame,
            radius,
            ..
        } => B5SurfaceCarrier::Analytic(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::new(*center, *frame, (*radius).into()),
        ))),
        B5Surface::Torus {
            center,
            frame,
            major_radius,
            minor_radius,
            ..
        } => B5SurfaceCarrier::Analytic(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            cadmpeg_ir::geometry::analytic::TorusSurface::new(
                *center,
                *frame,
                *major_radius,
                (*minor_radius).into(),
            ),
        ))),
        B5Surface::Nurbs(surface) => B5SurfaceCarrier::Analytic(SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Nurbs(surface.clone()),
        )),
        B5Surface::UnresolvedNurbs { .. } | B5Surface::Unknown { .. } => {
            B5SurfaceCarrier::Procedural(B5ProceduralSurface::Unresolved)
        }
        B5Surface::RollingBall {
            carrier_object_id,
            definition,
        } => B5SurfaceCarrier::Procedural(B5ProceduralSurface::RollingBall {
            carrier_object_id: *carrier_object_id,
            definition,
        }),
        B5Surface::Revolution {
            profile_curve,
            axis_origin,
            axis_direction,
            angular_scale,
            profile_range,
            angular_range,
            ..
        } => B5SurfaceCarrier::Procedural(B5ProceduralSurface::Revolution {
            profile_curve: *profile_curve,
            axis_origin: *axis_origin,
            axis_direction: *axis_direction,
            angular_scale: *angular_scale,
            bounds: [*profile_range, *angular_range],
        }),
    }
}

pub(super) fn neutral_surface(
    ctx: &DecodeContext<'_>,
    surface: &B5Surface,
    graph: &B5Graph,
    surface_id: u32,
    payload: &UnknownId,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<SurfacePlan, CodecError> {
    let carrier = match surface_carrier(surface) {
        B5SurfaceCarrier::Analytic(geometry) => {
            return Ok(SurfacePlan {
                geometry,
                procedure: None,
            })
        }
        B5SurfaceCarrier::Procedural(carrier) => carrier,
    };
    if let Some(extrusion) = super::resolved_extrusion_surface(ctx, graph, surface_id, refusal)? {
        return Ok(SurfacePlan {
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                record: Some(payload.clone()),
            }),
            // The resolved extrusion is retained by the surface plan.
            procedure: { Some(SurfaceProcedure::Extrusion(Box::new(extrusion))) },
        });
    }
    let mut procedure = None;
    let geometry = match carrier {
        B5ProceduralSurface::Unresolved => {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                record: Some(payload.clone()),
            })
        }
        B5ProceduralSurface::RollingBall {
            carrier_object_id,
            definition,
        } => {
            procedure = Some(SurfaceProcedure::RollingBall {
                carrier_object_id,
                definition: Box::new(copy_rolling_ball_definition(definition)?),
            });
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                record: Some(payload.clone()),
            })
        }
        B5ProceduralSurface::Revolution {
            profile_curve,
            axis_origin,
            axis_direction,
            angular_scale,
            bounds,
        } => {
            let record = format_args!("b5 revolution surface record #{surface_id}");
            let interval = bounds[0].endpoints();
            let directrix = match graph.profiles.get(&profile_curve) {
                Some(profile) => profile_nurbs(profile, interval, &record, refusal)
                    .map(|curve| (curve, profile_arc(profile, interval))),
                None => super::resolved_revolution_profile(
                    ctx,
                    graph,
                    profile_curve,
                    bounds[0],
                    refusal,
                )?
                .map(|curve| (curve, None)),
            };
            match revolution_surface(
                directrix,
                (axis_origin, axis_direction),
                angular_scale,
                bounds.map(IncreasingParameterInterval::endpoints),
                &record,
                refusal,
            ) {
                Some((surface, plan)) => {
                    procedure = Some(SurfaceProcedure::Revolution(plan));
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface))
                }
                None => SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: Some(payload.clone()),
                }),
            }
        }
    };

    Ok(SurfacePlan {
        geometry,
        procedure,
    })
}

pub(in crate::families) fn copy_rolling_ball_definition(
    definition: &ProceduralSurfaceDefinition,
) -> Result<ProceduralSurfaceDefinition, CodecError> {
    let ProceduralSurfaceDefinition::RollingBallJet(jet) = definition else {
        return Err(CodecError::malformed(
            "B5 rolling-ball carrier requires a jet definition",
        ));
    };
    let stations = jet.stations().to_vec();
    Ok(ProceduralSurfaceDefinition::RollingBallJet(
        cadmpeg_ir::geometry::blends::RollingBallJetStations::from_parts(jet.degree(), stations)
            .map_err(CodecError::malformed)?,
    ))
}

#[cfg(test)]
mod carrier_resource_tests {
    use super::{surface_carrier, B5SurfaceCarrier};
    use crate::families::b5::graph::B5Surface;
    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
    use cadmpeg_ir::math::Point3;

    #[test]
    fn bilinear_nurbs_surface_maps_to_an_analytic_carrier() {
        let surface = B5Surface::Nurbs(
            NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
                NurbsSurfaceLanes::new(vec![vec![Point3::new(0.0, 0.0, 0.0); 2]; 2], None),
                false,
            )
            .expect("valid bilinear surface"),
        );
        let admitted = surface_carrier(&surface);
        assert!(matches!(admitted, B5SurfaceCarrier::Analytic(_)));
    }
}

pub(super) fn revolution_surface(
    directrix: Option<(NurbsCurve, Option<RationalArc>)>,
    axis: (FinitePoint3, UnitVector3),
    angular_scale: PositiveReal,
    bounds: [[f64; 2]; 2],
    record: &dyn std::fmt::Display,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<(NurbsSurface, RevolutionPlan)> {
    let (axis_origin, axis_direction) = axis;
    let (directrix, profile_arc) = directrix?;
    let [parameter_interval, native_angular_interval] = bounds;
    let angular_interval = [
        native_angular_interval[0] / angular_scale.get(),
        native_angular_interval[1] / angular_scale.get(),
    ];
    let turn = crate::nurbs::bounded_arc(angular_interval, native_angular_interval)?;
    let surface = revolve_nurbs(
        &directrix,
        (axis_origin.get(), axis_direction),
        turn,
        record,
        refusal,
    )?;
    Some((
        surface,
        RevolutionPlan {
            directrix,
            axis_origin,
            axis_direction,
            profile_arc,
            turn,
            parameter_interval,
        },
    ))
}

pub(super) fn profile_nurbs(
    profile: &B5Profile,
    interval: [f64; 2],
    record: &dyn std::fmt::Display,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<NurbsCurve> {
    let [lower, upper] = profile.parameter_range().endpoints();
    if interval[0] < lower || interval[1] > upper {
        return None;
    }
    match profile {
        B5Profile::Line {
            point, direction, ..
        } => crate::nurbs::note_refusal(
            cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                1,
                vec![interval[0], interval[0], interval[1], interval[1]],
                interval
                    .into_iter()
                    .map(|parameter| {
                        point3(add(coordinates(*point), scale(direction.get(), parameter)))
                    })
                    .collect::<Vec<_>>(),
                None,
                false,
            ),
            refusal,
            format_args!("b5 line profile of a revolution surface: {record}"),
        ),
        B5Profile::Conic {
            center,
            directions,
            scale,
            ..
        } => {
            let [x, y] = directions.map(|direction| <[f64; 3]>::from(direction.get()));
            rational_arc(
                coordinates(*center),
                (x, y),
                scale.get(),
                interval,
                record,
                refusal,
            )
        }
        B5Profile::Arc {
            center,
            direction_x,
            direction_y,
            radius,
            ..
        } => rational_arc(
            coordinates(*center),
            (direction_x.get(), direction_y.get()),
            radius.get(),
            interval,
            record,
            refusal,
        ),
    }
}

pub(super) fn rational_arc(
    center: [f64; 3],
    (direction_x, direction_y): ([f64; 3], [f64; 3]),
    radius: f64,
    interval: [f64; 2],
    record: &dyn std::fmt::Display,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<NurbsCurve> {
    let [x, y] = [direction_x, direction_y].map(|axis| Vector3::from(axis).scale(radius));
    crate::nurbs::note_refusal(
        native_arc(interval, radius)?.curve(center.into(), x, y),
        refusal,
        format_args!("b5 rational arc profile of a revolution surface: {record}"),
    )
}

pub(in crate::families) fn revolve_nurbs(
    profile: &NurbsCurve,
    (axis_origin, axis_direction): (Point3, UnitVector3),
    turn: RationalArc,
    record: &dyn std::fmt::Display,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<NurbsSurface> {
    crate::nurbs_surface_control_count(profile.pole_count(), turn.poles().count())?;
    crate::nurbs::note_refusal(
        NurbsSurface::revolved(profile, axis_origin, axis_direction, turn, false),
        refusal,
        format_args!("b5 revolution surface built from its profile: {record}"),
    )
}

/// The arc along the parameter of a circular or elliptical profile over
/// `interval`.
fn profile_arc(profile: &B5Profile, interval: [f64; 2]) -> Option<RationalArc> {
    match profile {
        B5Profile::Line { .. } => None,
        B5Profile::Conic { scale, .. } => native_arc(interval, scale.get()),
        B5Profile::Arc { radius, .. } => native_arc(interval, radius.get()),
    }
}

/// The arc over the native parameter `interval`, which is the angle times
/// `scale`.
fn native_arc(interval: [f64; 2], scale: f64) -> Option<RationalArc> {
    crate::nurbs::bounded_arc(interval.map(|parameter| parameter / scale), interval)
}

/// Emit the referenced surfaces, their procedural definitions, and the offset
/// procedural surfaces, returning the map from `object_id` to emitted
/// [`SurfaceId`]. Consumes the planned surfaces out of the transfer plan.
pub(super) fn emit_surfaces(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    graph: &B5Graph,
    plan: &mut TransferPlan,
    admission: &mut crate::families::FamilyEntityAdmission<'_, '_>,
) -> Result<HashMap<u32, SurfaceId>, cadmpeg_core::CodecError> {
    let surface_plan: BTreeMap<u32, SurfacePlan> = std::mem::take(&mut plan.surface_plan);
    let namespace = cadmpeg_ir::identity_namespace!("catia", "b5", "surface");
    let planned = surface_plan.keys().copied().collect::<Vec<_>>();
    let mut surface_ids = HashMap::new();
    for &object_id in &planned {
        let id = crate::resource::compose_u32_id(&namespace, object_id, SurfaceId::mint)?;
        surface_ids.insert(object_id, id);
    }
    let mut stated_directrices = HashSet::new();
    let mut face_surfaces = HashSet::new();
    for face in &graph.faces {
        face_surfaces.insert(face.surface);
    }
    for (object_id, plan) in surface_plan {
        let id = surface_ids[&object_id].clone();
        let revolution_cache = matches!(
            plan.procedure.as_ref(),
            Some(SurfaceProcedure::Revolution(_))
        );
        let rolling_ball_carrier = matches!(
            plan.procedure.as_ref(),
            Some(SurfaceProcedure::RollingBall { .. })
        );
        let exact_procedural_carrier = rolling_ball_carrier
            || matches!(
                plan.procedure.as_ref(),
                Some(SurfaceProcedure::Extrusion(_))
            );
        annotations.exactness(
            &id,
            if exact_procedural_carrier {
                Exactness::ByteExact
            } else if matches!(
                plan.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            ) {
                Exactness::Unknown
            } else if revolution_cache {
                Exactness::Derived
            } else {
                Exactness::ByteExact
            },
        );
        if revolution_cache {
            annotations.derived(&id, "geometry")?;
        }
        let model_id = id.clone();
        admission.charge()?;
        ir.geometry.surfaces.push(Surface {
            id: model_id,
            geometry: plan.geometry,
            source_object: Some(cgm_source("surface", object_id)?),
        });
        match plan.procedure {
            Some(SurfaceProcedure::Extrusion(extrusion)) => {
                emit_extrusion_procedure(
                    (ir, &mut stated_directrices),
                    annotations,
                    &surface_ids,
                    &id,
                    object_id,
                    *extrusion,
                    admission,
                )?;
            }
            Some(SurfaceProcedure::Revolution(revolution)) => {
                let directrix_id = crate::resource::compose_u32_id(
                    &cadmpeg_ir::identity_namespace!("catia", "b5", "profile"),
                    object_id,
                    CurveId::mint,
                )?;
                annotations.exactness(&directrix_id, Exactness::Derived);
                annotations.derived(&directrix_id, "geometry")?;
                admission.charge()?;
                ir.geometry.curves.push(Curve {
                    parameter_range: None,
                    id: directrix_id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                        revolution.directrix,
                    )),
                    source_object: None,
                });
                let procedural_id = crate::resource::compose_u32_id(
                    &cadmpeg_ir::identity_namespace!("catia", "b5", "procedural-surface"),
                    object_id,
                    ProceduralSurfaceId::mint,
                )?;
                annotations.exactness(&procedural_id, Exactness::Derived);
                admission.charge()?;
                let _attached = ir.geometry.add_procedural_surface(
                    &id,
                    cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction::try_new(
                        directrix_id,
                        (revolution.axis_origin, revolution.axis_direction),
                        revolution.turn.range(),
                        Some(revolution.turn.domain()),
                        Some(revolution.parameter_interval),
                        false,
                        None,
                    )
                    .map(|admitted_payload| {
                        ProceduralSurface::new(
                            procedural_id,
                            ProceduralSurfaceDefinition::Revolution(admitted_payload),
                            None,
                        )
                    })
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                );
            }
            Some(SurfaceProcedure::RollingBall {
                carrier_object_id: _,
                definition,
            }) if graph
                .canonical_surface_id(object_id)
                .is_some_and(|id| !graph.offset_surfaces.contains_key(&id)) =>
            {
                let procedural_id = crate::resource::compose_u32_id(
                    &cadmpeg_ir::identity_namespace!("catia", "b5", "rolling-ball"),
                    object_id,
                    ProceduralSurfaceId::mint,
                )?;
                annotations.exactness(&procedural_id, Exactness::ByteExact);
                admission.charge()?;
                let _attached = ir.geometry.add_procedural_surface(
                    &id,
                    ProceduralSurface::new(procedural_id, *definition, None),
                );
            }
            Some(SurfaceProcedure::RollingBall { .. }) | None => {}
        }
    }
    for &object_id in &planned {
        let Some(construction_id) = graph.canonical_surface_id(object_id) else {
            continue;
        };
        let Some(offset) = graph.offset_surfaces.get(&construction_id) else {
            continue;
        };
        if offset.carrier_kind == super::super::graph::B5OffsetCarrierKind::Cone {
            continue;
        }
        let (Some(surface), Some(support)) = (
            surface_ids.get(&object_id),
            surface_ids.get(&offset.source_surface),
        ) else {
            continue;
        };
        let procedural_id = crate::resource::compose_u32_id(
            &cadmpeg_ir::identity_namespace!("catia", "b5", "offset"),
            object_id,
            ProceduralSurfaceId::mint,
        )?;
        annotations.exactness(&procedural_id, Exactness::Derived);
        let record_bounds = super::parameter_record_bounds(offset.parameter_bounds);
        admission.charge()?;
        let _attached = ir.geometry.add_procedural_surface(
            &surface.clone(),
            ProceduralSurface::new(
                procedural_id,
                ProceduralSurfaceDefinition::Offset(
                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                        support.clone(),
                        offset.distance,
                    ),
                ),
                Some(record_bounds),
            ),
        );
    }
    Ok(surface_ids)
}

/// Several surfaces can name one directrix, which `stated_directrices` holds
/// after its first surface.
fn emit_extrusion_procedure(
    (ir, stated_directrices): (&mut CadIr, &mut HashSet<CurveId>),
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    surface_ids: &HashMap<u32, SurfaceId>,
    surface_id: &SurfaceId,
    surface_object_id: u32,
    extrusion: super::ResolvedExtrusionSurface,
    admission: &mut crate::families::FamilyEntityAdmission<'_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let directrix_id = crate::resource::compose_u32_id(
        &cadmpeg_ir::identity_namespace!("catia", "b5", "extrusion-directrix"),
        extrusion.directrix_object_id,
        CurveId::mint,
    )?;
    let record_bounds = super::parameter_record_bounds(extrusion.parameter_bounds);
    match extrusion.directrix {
        _ if !stated_directrices.insert(directrix_id.clone()) => {}
        super::ResolvedExtrusionDirectrix::SurfaceCurve { curve, .. } => {
            annotations.exactness(&directrix_id, Exactness::Derived);
            admission.charge()?;
            ir.geometry.curves.push(Curve {
                parameter_range: None,
                id: directrix_id.clone(),
                geometry: curve,
                source_object: Some(cgm_source("curve", extrusion.directrix_object_id)?),
            });
        }
        super::ResolvedExtrusionDirectrix::Offset {
            source_object_id,
            support,
            source_curve,
            source_parameter_range,
            distance,
            direction,
        } => {
            let source_id = crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "b5", "extrusion-directrix-source"),
                source_object_id,
                CurveId::mint,
            )?;
            if stated_directrices.insert(source_id.clone()) {
                annotations.exactness(&source_id, Exactness::Derived);
                admission.charge()?;
                ir.geometry.curves.push(Curve {
                    parameter_range: None,
                    id: source_id.clone(),
                    geometry: source_curve,
                    source_object: Some(cgm_source("curve", source_object_id)?),
                });
            }
            annotations.exactness(&directrix_id, Exactness::Unknown);
            admission.charge()?;
            ir.geometry.curves.push(Curve {
                parameter_range: None,
                id: directrix_id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
                source_object: Some(cgm_source("curve", extrusion.directrix_object_id)?),
            });
            let procedure_id = crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "b5", "extrusion-directrix-procedure"),
                extrusion.directrix_object_id,
                ProceduralCurveId::mint,
            )?;
            annotations.exactness(&procedure_id, Exactness::ByteExact);
            admission.charge()?;
            let _attached = ir.geometry.add_procedural_curve(&directrix_id.clone(), ProceduralCurve::new(
                    procedure_id,
                    ProceduralCurveDefinition::Offset(
                        cadmpeg_ir::geometry::curve_payloads::OffsetCurveConstruction::along_direction(
                            source_id,
                            distance,
                            direction,
                            Some(surface_ids[&support.surface_object_id].clone()),
                            source_parameter_range,
                        ),
                    ),
                ));
        }
    }
    let procedure_id = crate::resource::compose_u32_id(
        &cadmpeg_ir::identity_namespace!("catia", "b5", "extrusion"),
        surface_object_id,
        ProceduralSurfaceId::mint,
    )?;
    annotations.exactness(&procedure_id, Exactness::ByteExact);
    admission.charge()?;
    let _attached = ir.geometry.add_procedural_surface(
        surface_id,
        ProceduralSurface::new(
            procedure_id,
            ProceduralSurfaceDefinition::Extrusion(
                cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::legacy(
                    directrix_id,
                    Some(extrusion.directrix_parameter_range.into()),
                    extrusion.direction.into(),
                    None,
                    None,
                ),
            ),
            Some(record_bounds),
        ),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::emit_extrusion_procedure;
    use crate::families::b5::transfer::surfaces::revolve_nurbs;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::CurveGeometry;
    use cadmpeg_ir::geometry::SolvedCurveGeometry;
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::geometry::Surface;
    use cadmpeg_ir::geometry::SurfaceGeometry;
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::AnnotationBuilder;
    use std::collections::HashMap;

    use cadmpeg_ir::math::Vector3;

    use crate::families::b5::transfer::{
        ResolvedExtrusionDirectrix, ResolvedExtrusionSupport, ResolvedExtrusionSurface,
    };

    #[test]
    fn extrusion_emits_exact_reference_lift_without_intersection() {
        let support_ids = HashMap::from([
            (
                10,
                SurfaceId::mint("catia:test:surface#support-10".to_string())
                    .expect("identity grammar"),
            ),
            (
                20,
                SurfaceId::mint("catia:test:surface#support-20".to_string())
                    .expect("identity grammar"),
            ),
        ]);
        let extrusion = ResolvedExtrusionSurface {
            surface_object_id: 30,
            directrix_object_id: 40,
            directrix_parameter_range: crate::test_support::test_b5::increasing([0.0, 1.0]),
            direction: crate::test_support::test_b5::unit([0.0, 0.0, 1.0]),
            parameter_bounds: crate::test_support::test_b5::increasing_bounds([
                [0.0, 1.0],
                [-2.0, 3.0],
            ]),
            directrix: ResolvedExtrusionDirectrix::SurfaceCurve {
                support: ResolvedExtrusionSupport {
                    surface_object_id: 10,
                    surface: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                            Vector3::new(1.0, 0.0, 0.0),
                            Vector3::new(0.0, 1.0, 0.0),
                        )
                        .expect("valid plane"),
                    )),
                },
                curve: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 1.0, 0.0),
                    )
                    .expect("exact reference lift"),
                )),
            },
        };
        let mut ir = CadIr::empty();
        let mut stated_directrices = std::collections::HashSet::new();
        // Two surfaces name the same directrix object.
        for surface_object_id in [30, 31] {
            let surface_id =
                SurfaceId::mint(format!("catia:test:surface#result-{surface_object_id}"))
                    .expect("identity grammar");
            ir.geometry.surfaces.push(Surface {
                id: surface_id.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
                source_object: None,
            });
            crate::test_support::with_service_context(|ctx| {
                let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
                emit_extrusion_procedure(
                    (&mut ir, &mut stated_directrices),
                    &mut AnnotationBuilder::new(),
                    &support_ids,
                    &surface_id,
                    surface_object_id,
                    extrusion.clone(),
                    &mut admission,
                )
                .expect("service limits admit the extrusion procedure");
            });
        }

        assert_eq!(ir.geometry.curves.len(), 1);
        assert_eq!(ir.geometry.procedural_surfaces.len(), 2);
        assert!(matches!(
            &ir.geometry.curves[0].geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
        ));
        assert!(ir.geometry.procedural_curves.is_empty());
        assert!(match ir.geometry.procedural_surfaces[0].definition() {
            ProceduralSurfaceDefinition::Extrusion(matched_payload) =>
                matches!((&matched_payload.parameter_interval().map(cadmpeg_ir::units::FiniteVector::get), matched_payload.direction(), &matched_payload.native_position(),), (Some([0.0, 1.0]), direction, None,) if *direction == Vector3::new(0.0, 0.0, 1.0)),
            _ => false,
        });
        assert_eq!(
            ir.geometry.procedural_surfaces[0]
                .record_bounds()
                .map(cadmpeg_ir::geometry::RecordBounds::get),
            Some([Some(0.0), Some(1.0), Some(-2.0), Some(3.0)])
        );
    }

    #[test]
    fn quarter_turn_revolution_of_a_line_builds_a_nurbs_surface() {
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;
        use cadmpeg_ir::math::Point3;
        let profile = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 0.0, 1.0)],
            None,
            false,
        )
        .expect("valid revolution profile");
        let admitted = revolve_nurbs(
            &profile,
            (
                Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::units::UnitVector3::Z_AXIS,
            ),
            crate::nurbs::bounded_arc([0.0, std::f64::consts::FRAC_PI_2], [0.0, 1.0])
                .expect("a quarter turn"),
            &"test record",
            &mut crate::nurbs::LaneRefusals::new(),
        );
        assert!(admitted.is_some());
    }
}
