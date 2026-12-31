// SPDX-License-Identifier: Apache-2.0
//! Resolved revolution B-rep transfer.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::feature_history::axes::revolution_axis_for_transfer;
use super::super::sketch::intersect::section_point_in_model;
use super::super::sketch_ids::{definition_id_counts, model_sketch_id_with_counts};
use super::super::uniqueness::{
    unique_feature_definition_for_transform, unique_section_transforms,
};
use super::pcurves::{
    add_extrusion_pcurve, revolution_face_sense, revolution_profile_boundary_pcurve,
    revolved_brep_surface, RevolutionBoundary, SweptPcurve,
};
use super::profiles::{
    extrusion_profile_signed_area, ordered_extrusion_profiles, resolved_sketch_profiles_with_reason,
};
use super::surfaces::revolved_section_circle;
use crate::container::ContainerScan;
use crate::decode::sketch_transfer::recipe::{
    current_additive_feature_recipe, feature_is_first_material_operation,
    feature_revolution_extent, feature_section_sweep_semantics_conflict,
    unique_feature_revolution_extent,
};
use crate::lane_refusal::JoinedLaneRecords;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{Curve, Surface};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, Face, Loop as IrLoop, PcurveUse, Point, Region, Sense, Shell,
    Vertex,
};
use cadmpeg_ir::AnnotationBuilder;

fn revolution_identity<I>(
    feature_id: u32,
    suffix: impl std::fmt::Display,
) -> Result<I, cadmpeg_core::CodecError>
where
    I: TryFrom<String, Error = cadmpeg_ir::ids::IdentityError>,
{
    super::feature_brep_identity(&crate::identity::FEATURE_REVOLUTION, feature_id, suffix)
}

fn push_revolution_loss(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    feature_id: u32,
    stem: &'static str,
    records: &[String],
) {
    let message = if records.is_empty() {
        format!("Revolution feature {feature_id} {stem}.")
    } else {
        format!(
            "Revolution feature {feature_id} {stem}: {}",
            JoinedLaneRecords(records)
        )
    };
    losses.push(
        crate::loss::CreoLossCode::BrepTransferIncomplete
            .note(message)
            .with_entity(crate::identity::text(
                &crate::identity::MODEL_FEATURE,
                feature_id,
            )),
    );
}

pub(in super::super) fn transfer_resolved_revolution_breps(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let counts = definition_id_counts(scan);
    let native_solid_features = super::revolution_carriers::native_solid_feature_ids(scan, ir);
    let mut transferred = 0_usize;
    for transform in unique_section_transforms(&scan.features.section_transforms) {
        let Some(feature_id) = transform.feature_id else {
            continue;
        };
        if native_solid_features.contains(&feature_id) {
            continue;
        }
        if feature_section_sweep_semantics_conflict(scan, feature_id)
            || current_additive_feature_recipe(&scan.features.operations, feature_id)
                != Some(crate::feature::operations::FeatureRecipeKind::Revolve)
            || !feature_is_first_material_operation(scan, feature_id)
        {
            continue;
        }
        let body_id: BodyId = revolution_identity(feature_id, "body")?;
        if ir.geometry.bodies.iter().any(|body| body.id == body_id) {
            continue;
        }
        let mut skip = |stem| push_revolution_loss(losses, feature_id, stem, &[]);
        if unique_feature_revolution_extent(&scan.features.revolution_extents, feature_id).is_none()
        {
            skip("has no single angular extent; its B-rep was skipped");
            continue;
        }
        let Some(definition) =
            unique_feature_definition_for_transform(&scan.features.definitions, transform)
        else {
            skip("has no single definition for its placed section; its B-rep was skipped");
            continue;
        };
        let extent = feature_revolution_extent(scan, feature_id);
        let Some(axis) = revolution_axis_for_transfer(
            ctx,
            scan,
            ir,
            source_carriers,
            feature_id,
            (definition, transform),
            extent,
        )?
        else {
            skip("has no resolved axis; its B-rep was skipped");
            continue;
        };
        let Some(sketch_id) = model_sketch_id_with_counts(&counts, definition) else {
            skip("has no sketch of its section; its B-rep was skipped");
            continue;
        };
        let profiles = match resolved_sketch_profiles_with_reason(ctx, source_carriers, &sketch_id)?
        {
            Ok(profiles) => profiles,
            Err(reason) => {
                losses.push(
                    crate::loss::CreoLossCode::BrepTransferIncomplete
                        .note(format!(
                            "Revolution feature {feature_id} {reason}; its B-rep was skipped."
                        ))
                        .with_entity(crate::identity::text(
                            &crate::identity::MODEL_FEATURE,
                            feature_id,
                        )),
                );
                continue;
            }
        };
        // Each profile with the area that is positive where the material lies
        // on the left of its curves.
        let profiles = if let [profile] = profiles.as_slice() {
            let Some(area) = extrusion_profile_signed_area(profile) else {
                push_revolution_loss(
                    losses,
                    feature_id,
                    "has a section profile that encloses no area; its B-rep was skipped",
                    &[],
                );
                continue;
            };
            profiles.into_iter().map(|p| (p, area.get())).collect()
        } else {
            let mut refusal = crate::lane_refusal::LaneRefusals::new();
            let Some(ordered) = ordered_extrusion_profiles(ctx, profiles, &mut refusal)? else {
                push_revolution_loss(
                    losses,
                    feature_id,
                    "has closed profiles that bound no one region; its B-rep was skipped",
                    &refusal.take_records(),
                );
                continue;
            };
            // The outer profile is counterclockwise and each hole is
            // clockwise, so the material is on the left of every one.
            ordered
                .iter()
                .map(|profile| (profile.entities().clone(), profile.area().abs()))
                .collect::<Vec<_>>()
        };
        let mut rings = Vec::new();
        let mut refusal = crate::lane_refusal::LaneRefusals::new();
        let mut skipped = None;
        for (profile, area) in profiles {
            match prepare_ring(
                ctx,
                (transform, &axis),
                feature_id,
                (profile, area),
                &mut refusal,
            )? {
                Ok(ring) => rings.push(ring),
                Err(stem) => {
                    skipped = Some(stem);
                    break;
                }
            }
        }
        if let Some(stem) = skipped {
            push_revolution_loss(losses, feature_id, stem, &refusal.take_records());
            continue;
        }
        let region_id: RegionId = revolution_identity(feature_id, "region")?;
        let mut shells = Vec::new();
        for (ring_index, ring) in rings.into_iter().enumerate() {
            // The outer ring keeps the plain identities of a sole profile.
            let ring_key = match ring_index {
                0 => String::new(),
                hole => format!("hole:{hole}:"),
            };
            let shell_id: ShellId =
                revolution_identity(feature_id, format_args!("{ring_key}shell"))?;
            let faces = admit_ring(
                ctx,
                ir,
                annotations,
                source_carriers,
                (transform, feature_id),
                (&ring_key, &shell_id),
                ring,
            )?;
            if faces.is_empty() {
                continue;
            }
            ctx.charge_entities(1, "admit Creo model shells")?;
            ir.geometry
                .shells
                .push(Shell::new(shell_id.clone(), region_id.clone()));
            shells.push(shell_id);
        }
        if shells.is_empty() {
            continue;
        }
        ctx.charge_entities(1, "admit Creo model regions")?;
        ir.geometry
            .regions
            .push(Region::new(region_id.clone(), body_id.clone(), shells));
        ctx.charge_entities(1, "admit Creo model bodies")?;
        source_carriers.admit_body(ir, Body::new(body_id, BodyKind::Solid))?;
        transferred = transferred.checked_add(1).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("revolution B-rep transfer count overflow")
        })?;
    }
    Ok(transferred)
}

/// One profile of a section, with every value that its faces need.
struct Ring {
    profile: Vec<super::profiles::ProfileEntity>,
    area: f64,
    vertex_curves: Vec<Option<cadmpeg_ir::geometry::CurveGeometry>>,
    circles_along_normal: Vec<bool>,
    surfaces: Vec<Option<cadmpeg_ir::geometry::SurfaceGeometry>>,
    boundaries: Vec<Vec<PrevalidatedRevolutionBoundary>>,
    face_senses: Vec<Option<Sense>>,
}

/// The ring of `profile`, or what the sources do not state for it.
fn prepare_ring(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    (transform, axis): (
        &crate::placement::FeatureSectionTransform,
        &crate::decode::operation::RevolutionAxis,
    ),
    feature_id: u32,
    (profile, area): (Vec<super::profiles::ProfileEntity>, f64),
    refusal: &mut crate::lane_refusal::LaneRefusals,
) -> Result<Result<Ring, &'static str>, cadmpeg_core::CodecError> {
    let mut vertex_curves = Vec::with_capacity(profile.len());
    let mut circles_along_normal = Vec::with_capacity(profile.len());
    let mut invalid_vertex_curve = false;
    for entity in &profile {
        match revolved_section_circle(transform, entity.start(), axis) {
            Some(circle) => {
                let along_normal = circle.leaves_along(transform.normal_vector());
                let Ok(geometry) = cadmpeg_ir::geometry::CurveGeometry::try_from(circle) else {
                    invalid_vertex_curve = true;
                    break;
                };
                vertex_curves.push(Some(geometry));
                circles_along_normal.push(along_normal);
            }
            None => {
                vertex_curves.push(None);
                circles_along_normal.push(false);
            }
        }
    }
    if invalid_vertex_curve {
        return Ok(Err(
            "has a vertex orbit circle with invalid curve parameters; its B-rep was skipped",
        ));
    }
    let mut surfaces = Vec::new();
    let mut complete = true;
    let count = profile.len();
    for (index, entity) in profile.iter().enumerate() {
        let next = index
            .checked_add(1)
            .and_then(|next| next.checked_rem(count))
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("revolution profile index overflow")
            })?;
        let Some(geometry) = entity.geometry().to_sketch() else {
            complete = false;
            break;
        };
        if vertex_curves[index].is_none()
            && vertex_curves[next].is_none()
            && matches!(
                geometry,
                crate::decode::section::SectionGeometry::Line { .. }
            )
        {
            surfaces.push(None);
            continue;
        }
        let Some(surface) = revolved_brep_surface(
            transform,
            &geometry,
            entity.reversed(),
            axis,
            &format_args!("revolution feature {feature_id} profile segment {index}"),
            &mut *refusal,
        ) else {
            complete = false;
            break;
        };
        surfaces.push(Some(surface));
    }
    let surface_geometries = complete.then_some(surfaces);
    let Some(surface_geometries) = surface_geometries else {
        return Ok(Err("states no revolved surface; its B-rep was skipped"));
    };
    let mut boundary_rows = Vec::new();
    let mut complete = true;
    for (index, segment) in profile.iter().enumerate() {
        let Some(surface_geometry) = surface_geometries[index].as_ref() else {
            boundary_rows.push(Vec::new());
            continue;
        };
        let next = index
            .checked_add(1)
            .and_then(|next| next.checked_rem(count))
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("revolution profile index overflow")
            })?;
        if vertex_curves[index].is_none()
            && vertex_curves[next].is_none()
            && matches!(
                segment.geometry(),
                super::profiles::ProfileGeometry::Line { .. }
            )
        {
            complete = false;
            break;
        }
        let mut segment_boundaries = Vec::new();
        for (section_point, present, boundary) in [
            (
                segment.start(),
                vertex_curves[index].is_some(),
                RevolutionBoundary::Start,
            ),
            (
                segment.end(),
                vertex_curves[next].is_some(),
                RevolutionBoundary::End,
            ),
        ] {
            if !present {
                continue;
            }
            let record = format!(
                "revolution feature {feature_id} profile segment {index} boundary {}",
                boundary.key()
            );
            let mut diagnostics =
                crate::lane_refusal::LaneRefusalContext::new(&record, &mut *refusal);
            let Some(row) = PrevalidatedRevolutionBoundary::new(
                transform,
                segment,
                surface_geometry,
                axis,
                (section_point, boundary),
                &mut diagnostics,
            )?
            else {
                complete = false;
                break;
            };
            segment_boundaries.push(row);
        }
        if !complete {
            break;
        }
        boundary_rows.push(segment_boundaries);
    }
    let boundaries = complete.then_some(boundary_rows);
    let Some(boundaries) = boundaries else {
        return Ok(Err(
            "has an unresolved boundary pcurve; its B-rep was skipped",
        ));
    };
    let mut face_senses = Vec::new();
    let mut complete = true;
    for (index, (segment, surface)) in profile.iter().zip(&surface_geometries).enumerate() {
        let Some(surface) = surface.as_ref() else {
            face_senses.push(None);
            continue;
        };
        let Some(sense) = revolution_face_sense(
            ctx,
            transform,
            segment,
            surface,
            axis,
            area,
            (
                &format_args!("revolution feature {feature_id} profile segment {index} face sense"),
                &mut *refusal,
            ),
        )?
        else {
            complete = false;
            break;
        };
        face_senses.push(Some(sense));
    }
    let face_senses = complete.then_some(face_senses);
    let Some(face_senses) = face_senses else {
        return Ok(Err("states no face sense; its B-rep was skipped"));
    };
    Ok(Ok(Ring {
        profile,
        area,
        vertex_curves,
        circles_along_normal,
        surfaces: surface_geometries,
        boundaries,
        face_senses,
    }))
}

/// Admits the vertices, edges and faces of `ring`, and returns its faces.
fn admit_ring(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
    (transform, feature_id): (&crate::placement::FeatureSectionTransform, u32),
    (ring_key, shell_id): (&str, &ShellId),
    ring: Ring,
) -> Result<Vec<FaceId>, cadmpeg_core::CodecError> {
    let Ring {
        profile,
        area,
        vertex_curves,
        circles_along_normal,
        surfaces: surface_geometries,
        boundaries,
        face_senses,
    } = ring;
    let count = profile.len();
    let mut vertices = ctx.alloc_filled(count, None, "creo revolution profile vertices")?;
    let mut edges = ctx.alloc_filled(count, None, "creo revolution profile edges")?;
    for (index, (entity, curve_geometry)) in profile.iter().zip(vertex_curves).enumerate() {
        let point_id: PointId =
            revolution_identity(feature_id, format_args!("{ring_key}point:vertex:{index}"))?;
        let vertex_id: VertexId =
            revolution_identity(feature_id, format_args!("{ring_key}vertex:{index}"))?;
        let position = section_point_in_model(transform, entity.start());
        let finite_position = cadmpeg_ir::scalar::FinitePoint3::new(Point3::from(position))
            .ok_or(Point::NON_FINITE_POSITION)
            .map_err(cadmpeg_core::CodecError::malformed)?;
        ctx.charge_entities(1, "admit Creo model points")?;
        source_carriers.admit_point(ir, Point::new(point_id.clone(), finite_position, None))?;
        ctx.charge_entities(1, "admit Creo model vertices")?;
        source_carriers.admit_vertex(ir, Vertex::new(vertex_id.clone(), point_id));
        vertices[index] = Some(vertex_id.clone());
        let Some(curve_geometry) = curve_geometry else {
            continue;
        };
        let curve_id: CurveId =
            revolution_identity(feature_id, format_args!("{ring_key}curve:vertex:{index}"))?;
        let edge_id: EdgeId =
            revolution_identity(feature_id, format_args!("{ring_key}edge:vertex:{index}"))?;
        source_carriers.admit_curve(ctx, ir, Curve::new(curve_id.clone(), curve_geometry))?;
        ctx.charge_entities(1, "admit Creo model edges")?;
        source_carriers.admit_edge(
            ctx,
            ir,
            Edge {
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    vertex_id.clone(),
                    vertex_id,
                )),
                ..Edge::new(
                    edge_id.clone(),
                    cadmpeg_ir::topology::EdgeCarrier::new(
                        Some(curve_id),
                        Some([0.0, std::f64::consts::TAU]),
                    )
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                )
            },
        )?;
        edges[index] = Some(edge_id);
    }
    let mut faces = Vec::new();
    for (index, ((surface_geometry, face_sense), boundaries)) in surface_geometries
        .into_iter()
        .zip(face_senses)
        .zip(boundaries)
        .enumerate()
    {
        let (Some(surface_geometry), Some(face_sense)) = (surface_geometry, face_sense) else {
            continue;
        };
        let next = index
            .checked_add(1)
            .and_then(|next| next.checked_rem(count))
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("revolution segment index overflow")
            })?;
        let surface_id: SurfaceId =
            revolution_identity(feature_id, format_args!("{ring_key}surface:{index}"))?;
        let face_id: FaceId =
            revolution_identity(feature_id, format_args!("{ring_key}face:{index}"))?;
        source_carriers.admit_surface(
            ctx,
            ir,
            Surface::new(surface_id.clone(), surface_geometry),
        )?;
        let mut loops = Vec::new();
        let mut emitted_boundaries = [false; 2];
        for PrevalidatedRevolutionBoundary {
            boundary,
            geometry: pcurve_geometry,
        } in boundaries
        {
            let (vertex_index, along_normal, slot) = match boundary {
                RevolutionBoundary::Start => (index, area < 0.0, 0),
                RevolutionBoundary::End => (next, area > 0.0, 1),
            };
            emitted_boundaries[slot] = true;
            let sense = if circles_along_normal[vertex_index] == along_normal {
                Sense::Forward
            } else {
                Sense::Reversed
            };
            let Some(edge_id) = edges[vertex_index].clone() else {
                continue;
            };
            let boundary_key = boundary.key();
            let loop_id: LoopId = revolution_identity(
                feature_id,
                format_args!("{ring_key}loop:{index}:{boundary_key}"),
            )?;
            let coedge_id: CoedgeId = revolution_identity(
                feature_id,
                format_args!("{ring_key}coedge:{index}:{boundary_key}"),
            )?;
            let radial_index = match boundary {
                RevolutionBoundary::Start => {
                    if index == 0 {
                        count.checked_sub(1).ok_or_else(|| {
                            cadmpeg_core::CodecError::malformed("revolution radial index underflow")
                        })?
                    } else {
                        index.checked_sub(1).ok_or_else(|| {
                            cadmpeg_core::CodecError::malformed("revolution radial index underflow")
                        })?
                    }
                }
                RevolutionBoundary::End => next,
            };
            let radial_boundary = boundary.opposite().key();
            let pcurve = add_extrusion_pcurve(
                ctx,
                ir,
                annotations,
                source_carriers,
                &surface_id,
                SweptPcurve {
                    id: revolution_identity::<PcurveId>(
                        feature_id,
                        format_args!("{ring_key}pcurve:{index}:{boundary_key}"),
                    )?,
                    source_offset: transform.offset,
                    geometry: pcurve_geometry,
                },
            )?;
            let ring_coedges = vec![coedge_id.clone()];
            ctx.charge_entities(1, "admit Creo model loops")?;
            ir.geometry.loops.push(IrLoop {
                id: loop_id.clone(),
                face: face_id.clone(),
                boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                    cadmpeg_ir::topology::LoopRing::new(ring_coedges, Vec::new())
                        .map_err(cadmpeg_core::CodecError::malformed)?,
                ),
            });
            let pcurve_uses = vec![PcurveUse::new(pcurve)];
            ctx.charge_entities(1, "admit Creo model coedges")?;
            source_carriers.admit_coedge(
                ctx,
                ir,
                Coedge {
                    pcurves: pcurve_uses,
                    ..Coedge::new(
                        coedge_id.clone(),
                        loop_id.clone(),
                        edge_id,
                        revolution_identity::<CoedgeId>(
                            feature_id,
                            format_args!("{ring_key}coedge:{radial_index}:{radial_boundary}"),
                        )?,
                        sense,
                    )
                },
            )?;
            loops.push(loop_id);
        }
        for (slot, vertex_index, boundary) in [
            (0, index, RevolutionBoundary::Start),
            (1, next, RevolutionBoundary::End),
        ] {
            if emitted_boundaries[slot] || edges[vertex_index].is_some() {
                continue;
            }
            let Some(vertex_id) = vertices[vertex_index].clone() else {
                continue;
            };
            let boundary_key = boundary.key();
            let loop_id: LoopId = revolution_identity(
                feature_id,
                format_args!("{ring_key}loop:{index}:{boundary_key}"),
            )?;
            ctx.charge_entities(1, "admit Creo model loops")?;
            ir.geometry.loops.push(IrLoop {
                id: loop_id.clone(),
                face: face_id.clone(),
                boundary: cadmpeg_ir::topology::LoopBoundary::Vertex {
                    vertex: vertex_id,
                    pcurves: Vec::new(),
                },
            });
            loops.push(loop_id);
        }
        ctx.charge_entities(1, "admit Creo model faces")?;
        source_carriers.admit_face(
            ir,
            Face::new(
                face_id.clone(),
                shell_id.clone(),
                surface_id,
                face_sense,
                cadmpeg_ir::topology::FaceLoops::unspecified(loops),
            ),
        );
        faces.push(face_id);
    }
    Ok(faces)
}

struct PrevalidatedRevolutionBoundary {
    boundary: RevolutionBoundary,
    geometry: cadmpeg_ir::geometry::pcurve::PcurveGeometry,
}

impl PrevalidatedRevolutionBoundary {
    fn new(
        transform: &crate::placement::FeatureSectionTransform,
        segment: &super::profiles::ProfileEntity,
        surface: &cadmpeg_ir::geometry::SurfaceGeometry,
        axis: &crate::decode::operation::RevolutionAxis,
        boundary_point: ([f64; 2], RevolutionBoundary),
        diagnostics: &mut crate::lane_refusal::LaneRefusalContext<'_, '_>,
    ) -> Result<Option<Self>, cadmpeg_core::CodecError> {
        let (section_point, boundary) = boundary_point;

        let Some(geometry) = revolution_profile_boundary_pcurve(
            transform,
            segment,
            surface,
            axis,
            (section_point, boundary),
            diagnostics,
        )?
        else {
            return Ok(None);
        };
        Ok(Some(Self { boundary, geometry }))
    }
}

#[cfg(test)]
mod tests;
