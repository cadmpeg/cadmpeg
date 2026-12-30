// SPDX-License-Identifier: Apache-2.0
//! Resolved extrusion B-rep transfer.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

#[cfg(test)]
use super::super::feature_history::draft::feature_allows_additive_linear_extrusion;
use super::super::feature_history::draft::feature_allows_additive_linear_extrusion_with;
use super::super::feature_history::link::generated_profile_entry_is_admissible;
use super::super::holes::placement::ExtrusionSpan;
use super::super::native::annotate;
use super::super::sketch::intersect::section_point_in_model;
use super::super::sketch_ids::{definition_id_counts, model_sketch_id_with_counts};
use super::super::uniqueness::{
    unique_feature_definition_for_transform, unique_section_transforms,
};
use super::circular::resolved_circular_extrusion_profile;
use super::extent::resolved_feature_extrusion_span;
use super::nurbs::{
    extrusion_brep_side_surface, oriented_sketch_nurbs_curve, placed_section_nurbs,
    translated_nurbs_curve,
};
use super::pcurves::{add_extrusion_pcurve, SweptPcurve};
#[cfg(test)]
use super::profiles::resolved_sketch_profiles;
use super::profiles::{
    arc_axis_sign, extrusion_cap_pcurve, extrusion_side_uvs, line_pcurve,
    ordered_extrusion_profiles, oriented_arc_range, resolved_sketch_profiles_with_reason,
    ProfileEntity, ProfileGeometry, ValidatedProfile,
};
use crate::container::ContainerScan;
use crate::decode::analytic::edges::nurbs_intrinsic_parameter_range;
use crate::decode::section::{Section, SectionGeometry};
use crate::decode::sketch_transfer::recipe::feature_is_first_material_operation;
use crate::lane_refusal::{JoinedLaneRecords, LaneRefusalContext, LaneRefusals};
use crate::vecmath::normalize;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    pcurve::PcurveGeometry, Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, Face, Loop as IrLoop, PcurveUse, Point, Region, Sense, Shell,
    Vertex,
};
use cadmpeg_ir::{AnnotationBuilder, Exactness};
use std::collections::{BTreeMap, BTreeSet};

const GENERATED_EXTRUSION_SIDE_KINDS: &[crate::surface::SurfaceKind] = &[
    crate::surface::SurfaceKind::Plane,
    crate::surface::SurfaceKind::Cylinder,
    crate::surface::SurfaceKind::Extrusion(crate::surface::ExtrusionVariant::Linear),
];

fn refused_lane_message(record: &str, records: &[String]) -> String {
    format!("Refused lanes on {record}: {}", JoinedLaneRecords(records))
}

fn generated_extrusion_identity<I>(
    key: impl std::fmt::Display,
) -> Result<I, cadmpeg_core::CodecError>
where
    I: TryFrom<String, Error = cadmpeg_ir::ids::IdentityError>,
{
    crate::identity::compose_checked(&crate::identity::FEATURE_EXTRUSION, key)
}

/// The sense of the side face over a profile entity that runs with the
/// material on its left. The normal of a planar or a ruled side is the
/// direction of the entity turned to its right, out of the material. The
/// normal of a cylinder points away from its axis, which lies in the material
/// only where the arc runs counterclockwise.
fn side_sense(geometry: &SectionGeometry, reversed: bool) -> Sense {
    match geometry {
        SectionGeometry::Arc { .. } | SectionGeometry::Circle { .. } if reversed => Sense::Reversed,
        _ => Sense::Forward,
    }
}

fn cap_coedge_ids(
    feature_id: u32,
    profile_index: usize,
    count: usize,
    side: &'static str,
    reversed: bool,
) -> Result<Vec<CoedgeId>, cadmpeg_core::CodecError> {
    let mut ids = Vec::new();
    for position in 0..count {
        let index = if reversed {
            count
                .checked_sub(1)
                .and_then(|last| last.checked_sub(position))
                .ok_or_else(|| cadmpeg_core::CodecError::malformed("cap coedge index overflow"))?
        } else {
            position
        };
        ids.push(generated_extrusion_identity(format_args!(
            "{feature_id}:coedge:{profile_index}:{index}:{side}"
        ))?);
    }
    Ok(ids)
}

fn copy_ring_coedges(ids: &[CoedgeId]) -> Result<Vec<CoedgeId>, cadmpeg_core::CodecError> {
    let mut copied = Vec::new();
    for id in ids {
        copied.push(crate::identity::copy_checked_id(id.as_str())?);
    }
    Ok(copied)
}

fn sketch_profiles_cover_generated_extrusion_sides(
    scan: &ContainerScan,
    feature_id: u32,
    section: &Section,
) -> bool {
    let mut profile_entity_set = BTreeSet::<&str>::new();
    let mut profile_count = 0_usize;
    for entity_use in section.profiles.iter().flatten() {
        let Some(next_count) = profile_count.checked_add(1) else {
            return false;
        };
        profile_count = next_count;
        let id = entity_use.entity.as_str();
        profile_entity_set.insert(id);
    }
    let mut expected_entity_set = BTreeSet::<&str>::new();
    let mut expected_count = 0_usize;
    for table in scan
        .features
        .entity_tables
        .iter()
        .filter(|table| table.feature_id == feature_id)
    {
        for entry in &table.entries {
            let Some(external_id) = entry.source_entity_id() else {
                continue;
            };
            let entity = super::super::sketch_ids::sketch_member_text(
                &section.id,
                "sketch_entity",
                external_id,
            );
            let Some(matched) = profile_entity_set.get(entity.as_str()) else {
                continue;
            };
            if !generated_profile_entry_is_admissible(
                feature_id,
                table,
                entry,
                GENERATED_EXTRUSION_SIDE_KINDS,
                &scan.surfaces.rows,
            ) {
                continue;
            }
            let Some(next_count) = expected_count.checked_add(1) else {
                return false;
            };
            expected_count = next_count;
            expected_entity_set.insert(*matched);
        }
    }
    expected_count > 0
        && expected_count == expected_entity_set.len()
        && profile_count == expected_entity_set.len()
        && profile_entity_set == expected_entity_set
}

struct ExtrusionPlan {
    span: ExtrusionSpan,
    profiles: Vec<ValidatedProfile>,
    /// The curves of the profile entities on the cap planes, for each profile.
    cap_pcurves: Vec<Vec<PcurveGeometry>>,
}

/// The extent and the profiles of the body that an extrusion feature makes, or
/// why the feature makes none.
fn extrusion_plan(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    counts: &BTreeMap<u32, usize>,
    ir: &CadIr,
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    transform: &crate::placement::FeatureSectionTransform,
    feature_id: u32,
) -> Result<Result<ExtrusionPlan, String>, cadmpeg_core::CodecError> {
    let Some(definition) =
        unique_feature_definition_for_transform(&scan.features.definitions, transform)
    else {
        return Ok(Err(
            "the placed section has no single feature definition".to_owned()
        ));
    };
    let Some(sketch_id) = model_sketch_id_with_counts(counts, definition) else {
        return Ok(Err("the section has no sketch".to_owned()));
    };
    let Some(span) =
        resolved_feature_extrusion_span(scan, ir, source_carriers, definition, transform)?
    else {
        return Ok(Err("the extent is not resolved".to_owned()));
    };
    let circle = resolved_circular_extrusion_profile(
        scan,
        source_carriers,
        transform,
        feature_id,
        &sketch_id,
    )
    .and_then(|([u, v], radius)| {
        SectionGeometry::circle(Point2::new(u, v), Length::new(radius)?).ok()
    });
    let profiles = if let Some(circle) = circle {
        ProfileEntity::new(ctx, circle, false)?
            .map(|entity| vec![vec![entity]])
            .ok_or_else(|| "a section profile is not a closed chain of resolved curves".to_owned())
    } else if source_carriers.section(&sketch_id).is_some_and(|section| {
        sketch_profiles_cover_generated_extrusion_sides(scan, feature_id, section)
    }) {
        resolved_sketch_profiles_with_reason(ctx, source_carriers, &sketch_id, 1)?
    } else {
        return Ok(Err(
            "the section profiles are not the curves of the generated side surfaces".to_owned(),
        ));
    };
    let profiles = match profiles {
        Ok(profiles) => profiles,
        Err(reason) => return Ok(Err(reason)),
    };
    let mut refusal = LaneRefusals::new();
    let Some(profiles) = ordered_extrusion_profiles(ctx, profiles, &mut refusal)? else {
        return Ok(Err(format!(
            "refused extrusion profile validation: {}",
            JoinedLaneRecords(&refusal.take_records())
        )));
    };
    let mut cap_refusal = LaneRefusals::new();
    let mut missing_cap = None;
    let mut cap_pcurves = Vec::new();
    let entities = profiles.iter().map(|profile| profile.entities().len());
    let mut names = (0..entities.sum::<usize>())
        .map(|index| format!("extrusion feature {feature_id} profile entity {index}"));
    for profile in &profiles {
        let mut profile_caps = Vec::new();
        for (entity, name) in profile.entities().iter().zip(names.by_ref()) {
            let geometry = entity.geometry().to_sketch();
            let side = geometry.as_ref().and_then(|geometry| {
                extrusion_brep_side_surface(
                    transform,
                    geometry,
                    entity.reversed(),
                    [entity.start(), entity.end()],
                    span,
                    &mut LaneRefusalContext::new(&name, &mut refusal),
                )
            });
            let (Some(geometry), Some(_)) = (geometry, side) else {
                let records = refusal.take_records();
                return Ok(Err(if records.is_empty() {
                    format!("{name} states no side surface")
                } else {
                    format!(
                        "refused extrusion side lanes: {}",
                        JoinedLaneRecords(&records)
                    )
                }));
            };
            let cap = extrusion_cap_pcurve(
                &geometry,
                entity.reversed(),
                entity.start(),
                entity.end(),
                &format_args!("{name} cap"),
                &mut cap_refusal,
            );
            match cap {
                Some(cap) => profile_caps.push(cap),
                None => {
                    missing_cap.get_or_insert(name);
                }
            }
        }
        cap_pcurves.push(profile_caps);
    }
    let records = cap_refusal.take_records();
    if !records.is_empty() {
        return Ok(Err(format!(
            "refused extrusion cap lanes: {}",
            JoinedLaneRecords(&records)
        )));
    }
    if let Some(name) = missing_cap {
        return Ok(Err(format!("{name} cap states no pcurve geometry")));
    }
    Ok(Ok(ExtrusionPlan {
        span,
        profiles,
        cap_pcurves,
    }))
}

pub(in super::super) fn transfer_resolved_extrusion_breps(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    diagnostics: &mut crate::decode::surfaces::brep::BrepTransferDiagnostics,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<usize, cadmpeg_core::CodecError> {
    let schema_classes = crate::decode::sketch_transfer::recipe::FeatureSchemaClasses::new(scan);
    let counts = definition_id_counts(scan);
    let mut transferred = 0_usize;
    for transform in unique_section_transforms(&scan.features.section_transforms) {
        let Some(feature_id) = transform.feature_id else {
            continue;
        };
        if super::revolution_carriers::native_solid_contains_feature(scan, ir, feature_id) {
            continue;
        }
        if !feature_allows_additive_linear_extrusion_with(scan, &schema_classes, feature_id)
            || !feature_is_first_material_operation(scan, feature_id)
        {
            continue;
        }
        macro_rules! extrusion_id {
            ($id:ident, $suffix:literal $(, $part:expr)*) => {
                generated_extrusion_identity::<$id>(format_args!(concat!("{}:", $suffix), feature_id $(, $part)*))?
            };
        }
        macro_rules! copy_id {
            ($source:expr) => {
                crate::identity::copy_checked_id(($source).as_str())?
            };
        }
        let body_id = extrusion_id!(BodyId, "body");
        if ir.geometry.bodies.iter().any(|body| body.id == body_id) {
            continue;
        }
        let ExtrusionPlan {
            span,
            profiles,
            cap_pcurves,
        } = match extrusion_plan(
            ctx,
            scan,
            &counts,
            ir,
            source_carriers,
            transform,
            feature_id,
        )? {
            Ok(plan) => plan,
            Err(reason) => {
                diagnostics
                    .rejected_extrusion_bodies
                    .push((body_id, reason));
                continue;
            }
        };
        let length = span.upper() - span.lower();
        let region_id = extrusion_id!(RegionId, "region");
        let shell_id = extrusion_id!(ShellId, "shell");
        let bottom_face = extrusion_id!(FaceId, "face:bottom");
        let top_face = extrusion_id!(FaceId, "face:top");
        let mut shell_faces = Vec::new();
        for face in [&bottom_face, &top_face] {
            shell_faces.push(copy_id!(face));
        }
        for (profile_index, profile) in profiles.iter().enumerate() {
            for index in 0..profile.entities().len() {
                shell_faces.push(extrusion_id!(
                    FaceId,
                    "face:{}:side:{}",
                    profile_index,
                    index
                ));
            }
        }
        let shell = Shell::new(copy_id!(shell_id), copy_id!(region_id));
        let bottom_surface = extrusion_id!(SurfaceId, "surface:bottom");
        let top_surface = extrusion_id!(SurfaceId, "surface:top");
        for (id, offset) in [
            (&bottom_surface, span.lower()),
            (&top_surface, span.upper()),
        ] {
            annotate(
                annotations,
                id,
                "FeatDefs",
                cadmpeg_core::decode::u64_from_index(transform.offset),
                "extrusion_cap_plane",
                Exactness::Derived,
            )?;
            source_carriers.admit_surface(
                ctx,
                ir,
                Surface::new(
                    copy_id!(id),
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                            Point3::new(
                                transform.origin()[0] + offset * transform.normal()[0],
                                transform.origin()[1] + offset * transform.normal()[1],
                                transform.origin()[2] + offset * transform.normal()[2],
                            ),
                            transform.normal_vector(),
                            transform.u_axis_vector(),
                        )
                        .map_err(cadmpeg_core::CodecError::malformed)?,
                    )),
                ),
            )?;
        }

        let mut bottom_loops = Vec::new();
        let mut top_loops = Vec::new();
        for (profile_index, validated) in profiles.iter().enumerate() {
            let profile = validated.entities();
            let count = profile.len();
            let mut bottom_vertices = Vec::new();
            let mut top_vertices = Vec::new();
            for (index, entity) in profile.iter().enumerate() {
                let start = entity.start();

                for (side, offset, arena) in [
                    ("bottom", span.lower(), &mut bottom_vertices),
                    ("top", span.upper(), &mut top_vertices),
                ] {
                    let position = section_point_in_model(transform, start);
                    let side_key = match side {
                        "bottom" => cadmpeg_ir::identity_key!("bottom"),
                        "top" => cadmpeg_ir::identity_key!("top"),
                        _ => continue,
                    };
                    let point_id =
                        extrusion_id!(PointId, "point:{}:{}:{}", profile_index, index, &side_key);
                    let vertex_id =
                        extrusion_id!(VertexId, "vertex:{}:{}:{}", profile_index, index, &side_key);
                    let finite_position = cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(
                        position[0] + offset * transform.normal()[0],
                        position[1] + offset * transform.normal()[1],
                        position[2] + offset * transform.normal()[2],
                    ))
                    .ok_or(Point::NON_FINITE_POSITION)
                    .map_err(cadmpeg_core::CodecError::malformed)?;
                    ctx.charge_entities(1, "admit Creo model points")?;
                    source_carriers
                        .admit_point(ir, Point::new(copy_id!(point_id), finite_position, None))?;
                    ctx.charge_entities(1, "admit Creo model vertices")?;
                    source_carriers.admit_vertex(ir, Vertex::new(copy_id!(vertex_id), point_id));
                    arena.push(vertex_id);
                }
            }

            let mut bottom_edges = Vec::new();
            let mut top_edges = Vec::new();
            let mut vertical_edges = Vec::new();
            for (index, entity) in profile.iter().enumerate() {
                let geometry = entity.geometry();
                let Some(sketch_geometry) = geometry.to_sketch() else {
                    continue;
                };
                let reversed = entity.reversed();
                let start = entity.start();
                let end = entity.end();

                let next = index
                    .checked_add(1)
                    .and_then(|next| next.checked_rem(count))
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("profile ring index overflow")
                    })?;
                for (side, offset, vertices, arena) in [
                    ("bottom", span.lower(), &bottom_vertices, &mut bottom_edges),
                    ("top", span.upper(), &top_vertices, &mut top_edges),
                ] {
                    let side_key = match side {
                        "bottom" => cadmpeg_ir::identity_key!("bottom"),
                        "top" => cadmpeg_ir::identity_key!("top"),
                        _ => continue,
                    };
                    let curve_id =
                        extrusion_id!(CurveId, "curve:{}:{}:{}", profile_index, index, &side_key);
                    let edge_id =
                        extrusion_id!(EdgeId, "edge:{}:{}:{}", profile_index, index, &side_key);
                    let curve = match geometry {
                        ProfileGeometry::Line { .. } => {
                            let placed_start = section_point_in_model(transform, start);
                            let placed_end = section_point_in_model(transform, end);
                            let Some(direction) = normalize(std::array::from_fn(|axis| {
                                placed_end[axis] - placed_start[axis]
                            })) else {
                                continue;
                            };
                            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                                    Point3::new(
                                        placed_start[0] + offset * transform.normal()[0],
                                        placed_start[1] + offset * transform.normal()[1],
                                        placed_start[2] + offset * transform.normal()[2],
                                    ),
                                    Vector3::from(direction),
                                )
                                .map_err(cadmpeg_core::CodecError::malformed)?,
                            ))
                        }
                        ProfileGeometry::Arc { center, radius, .. }
                        | ProfileGeometry::Circle { center, radius } => {
                            let center = section_point_in_model(transform, [center.u, center.v]);
                            let axis_sign = arc_axis_sign(reversed);
                            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                                    Point3::new(
                                        center[0] + offset * transform.normal()[0],
                                        center[1] + offset * transform.normal()[1],
                                        center[2] + offset * transform.normal()[2],
                                    ),
                                    Vector3::new(
                                        axis_sign * transform.normal()[0],
                                        axis_sign * transform.normal()[1],
                                        axis_sign * transform.normal()[2],
                                    ),
                                    transform.u_axis_vector(),
                                    radius.get(),
                                )
                                .map_err(cadmpeg_core::CodecError::malformed)?,
                            ))
                        }
                        ProfileGeometry::Nurbs { .. } => {
                            let Some(nurbs) =
                                oriented_sketch_nurbs_curve(&sketch_geometry, reversed)
                            else {
                                continue;
                            };
                            let Some(placed) = placed_section_nurbs(transform, &nurbs) else {
                                continue;
                            };
                            let Some(translated) = translated_nurbs_curve(
                                &placed,
                                [
                                    offset * transform.normal()[0],
                                    offset * transform.normal()[1],
                                    offset * transform.normal()[2],
                                ],
                            ) else {
                                continue;
                            };
                            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(translated))
                        }
                    };
                    source_carriers.admit_curve(ctx, ir, Curve::new(copy_id!(curve_id), curve))?;
                    let param_range = match geometry {
                        ProfileGeometry::Line { .. } => {
                            Some([0.0, (end[0] - start[0]).hypot(end[1] - start[1])])
                        }
                        ProfileGeometry::Arc {
                            start_angle,
                            end_angle,
                            ..
                        } => oriented_arc_range(reversed, start_angle.get(), end_angle.get()),
                        ProfileGeometry::Circle { .. } => {
                            Some(IncreasingParameterInterval::TURN.endpoints())
                        }
                        ProfileGeometry::Nurbs { .. } => {
                            oriented_sketch_nurbs_curve(&sketch_geometry, reversed)
                                .and_then(|nurbs| nurbs_intrinsic_parameter_range(&nurbs))
                                .map(cadmpeg_ir::scalar::FiniteReal::raw_array)
                        }
                    };
                    ctx.charge_entities(1, "admit Creo model edges")?;
                    source_carriers.admit_edge(
                        ctx,
                        ir,
                        Edge {
                            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                                copy_id!(vertices[index]),
                                copy_id!(vertices[next]),
                            )),
                            ..Edge::new(
                                copy_id!(edge_id),
                                cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), param_range)
                                    .map_err(cadmpeg_core::CodecError::malformed)?,
                            )
                        },
                    )?;
                    arena.push(edge_id);
                }
                let curve_id = extrusion_id!(CurveId, "curve:{}:{}:vertical", profile_index, index);
                let edge_id = extrusion_id!(EdgeId, "edge:{}:{}:vertical", profile_index, index);
                let origin = section_point_in_model(transform, start);
                source_carriers.admit_curve(
                    ctx,
                    ir,
                    Curve::new(
                        copy_id!(curve_id),
                        CurveGeometry::Solved(SolvedCurveGeometry::Line(
                            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                                Point3::new(
                                    origin[0] + span.lower() * transform.normal()[0],
                                    origin[1] + span.lower() * transform.normal()[1],
                                    origin[2] + span.lower() * transform.normal()[2],
                                ),
                                transform.normal_vector(),
                            )
                            .map_err(cadmpeg_core::CodecError::malformed)?,
                        )),
                    ),
                )?;
                ctx.charge_entities(1, "admit Creo model edges")?;
                source_carriers.admit_edge(
                    ctx,
                    ir,
                    Edge {
                        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                            copy_id!(bottom_vertices[index]),
                            copy_id!(top_vertices[index]),
                        )),
                        ..Edge::new(
                            copy_id!(edge_id),
                            cadmpeg_ir::topology::EdgeCarrier::new(
                                Some(curve_id),
                                Some([0.0, length]),
                            )
                            .map_err(cadmpeg_core::CodecError::malformed)?,
                        )
                    },
                )?;
                vertical_edges.push(edge_id);
            }

            let bottom_loop = extrusion_id!(LoopId, "loop:{}:bottom", profile_index);
            let top_loop = extrusion_id!(LoopId, "loop:{}:top", profile_index);
            bottom_loops.push(copy_id!(bottom_loop));
            top_loops.push(copy_id!(top_loop));
            let bottom_coedges =
                cap_coedge_ids(feature_id, profile_index, count, "bottom-cap", true)?;
            let top_coedges = cap_coedge_ids(feature_id, profile_index, count, "top-cap", false)?;
            ctx.charge_entities(1, "admit Creo model loops")?;
            ir.geometry.loops.push(IrLoop {
                id: copy_id!(bottom_loop),
                face: copy_id!(bottom_face),
                boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                    cadmpeg_ir::topology::LoopRing::new(
                        copy_ring_coedges(&bottom_coedges)?,
                        Vec::new(),
                    )
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                ),
            });
            ctx.charge_entities(1, "admit Creo model loops")?;
            ir.geometry.loops.push(IrLoop {
                id: copy_id!(top_loop),
                face: copy_id!(top_face),
                boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                    cadmpeg_ir::topology::LoopRing::new(
                        copy_ring_coedges(&top_coedges)?,
                        Vec::new(),
                    )
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                ),
            });
            let caps = &cap_pcurves[profile_index];
            for ring_index in 0..count {
                let edge_index = count
                    .checked_sub(1)
                    .and_then(|last| last.checked_sub(ring_index))
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("bottom cap edge index overflow")
                    })?;
                let id = copy_id!(bottom_coedges[ring_index]);
                let bottom_pcurve = add_extrusion_pcurve(
                    ctx,
                    ir,
                    annotations,
                    source_carriers,
                    &bottom_surface,
                    SweptPcurve {
                        id: extrusion_id!(
                            PcurveId,
                            "pcurve:{}:{}:bottom-cap",
                            profile_index,
                            edge_index
                        ),
                        source_offset: transform.offset,
                        geometry: caps[edge_index].clone(),
                    },
                )?;
                ctx.charge_entities(1, "admit Creo model coedges")?;
                source_carriers.admit_coedge(
                    ctx,
                    ir,
                    Coedge {
                        pcurves: vec![PcurveUse::new(bottom_pcurve)],
                        ..Coedge::new(
                            id,
                            copy_id!(bottom_loop),
                            copy_id!(bottom_edges[edge_index]),
                            extrusion_id!(
                                CoedgeId,
                                "coedge:{}:{}:side-bottom",
                                profile_index,
                                edge_index
                            ),
                            Sense::Reversed,
                        )
                    },
                )?;
                let id = copy_id!(top_coedges[ring_index]);
                let top_pcurve = add_extrusion_pcurve(
                    ctx,
                    ir,
                    annotations,
                    source_carriers,
                    &top_surface,
                    SweptPcurve {
                        id: extrusion_id!(
                            PcurveId,
                            "pcurve:{}:{}:top-cap",
                            profile_index,
                            ring_index
                        ),
                        source_offset: transform.offset,
                        geometry: caps[ring_index].clone(),
                    },
                )?;
                ctx.charge_entities(1, "admit Creo model coedges")?;
                source_carriers.admit_coedge(
                    ctx,
                    ir,
                    Coedge {
                        pcurves: vec![PcurveUse::new(top_pcurve)],
                        ..Coedge::new(
                            id,
                            copy_id!(top_loop),
                            copy_id!(top_edges[ring_index]),
                            extrusion_id!(
                                CoedgeId,
                                "coedge:{}:{}:side-top",
                                profile_index,
                                ring_index
                            ),
                            Sense::Forward,
                        )
                    },
                )?;
            }

            for (index, entity) in profile.iter().enumerate() {
                let geometry = entity.geometry();
                let Some(sketch_geometry) = geometry.to_sketch() else {
                    continue;
                };
                let start = entity.start();

                let next = index
                    .checked_add(1)
                    .and_then(|next| next.checked_rem(count))
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("profile side index overflow")
                    })?;
                let surface_id =
                    extrusion_id!(SurfaceId, "surface:{}:side:{}", profile_index, index);
                let mut refusal = LaneRefusals::new();
                let record =
                    format!("extrusion feature {feature_id} profile {profile_index} side {index}");
                let mut diagnostics = LaneRefusalContext::new(&record, &mut refusal);
                let surface_geometry = extrusion_brep_side_surface(
                    transform,
                    &sketch_geometry,
                    profile[index].reversed(),
                    [start, profile[index].end()],
                    span,
                    &mut diagnostics,
                );
                let records = refusal.take_records();
                if !records.is_empty() {
                    return Err(cadmpeg_core::CodecError::malformed(refused_lane_message(
                        &record, &records,
                    )));
                }
                let Some(surface_geometry) = surface_geometry else {
                    break;
                };
                source_carriers.admit_surface(
                    ctx,
                    ir,
                    Surface::new(copy_id!(surface_id), surface_geometry),
                )?;
                let face_id = extrusion_id!(FaceId, "face:{}:side:{}", profile_index, index);
                let loop_id = extrusion_id!(LoopId, "loop:{}:side:{}", profile_index, index);
                let coedges = [
                    extrusion_id!(CoedgeId, "coedge:{}:{}:side-bottom", profile_index, index),
                    extrusion_id!(
                        CoedgeId,
                        "coedge:{}:{}:side-vertical-out",
                        profile_index,
                        next
                    ),
                    extrusion_id!(CoedgeId, "coedge:{}:{}:side-top", profile_index, index),
                    extrusion_id!(
                        CoedgeId,
                        "coedge:{}:{}:side-vertical-in",
                        profile_index,
                        index
                    ),
                ];
                ctx.charge_entities(1, "admit Creo model loops")?;
                ir.geometry.loops.push(IrLoop {
                    id: copy_id!(loop_id),
                    face: copy_id!(face_id),
                    boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                        cadmpeg_ir::topology::LoopRing::new(
                            copy_ring_coedges(&coedges)?,
                            Vec::new(),
                        )
                        .map_err(cadmpeg_core::CodecError::malformed)?,
                    ),
                });
                let edge_uses: [(EdgeId, Sense); 4] = [
                    (copy_id!(bottom_edges[index]), Sense::Forward),
                    (copy_id!(vertical_edges[next]), Sense::Forward),
                    (copy_id!(top_edges[index]), Sense::Reversed),
                    (copy_id!(vertical_edges[index]), Sense::Reversed),
                ];
                let side_uvs = extrusion_side_uvs(
                    &sketch_geometry,
                    profile[index].reversed(),
                    start,
                    profile[index].end(),
                    span,
                );
                for use_index in 0..4 {
                    let radial_next = match use_index {
                        0 => {
                            let bottom_index = count
                                .checked_sub(1)
                                .and_then(|last| last.checked_sub(index))
                                .ok_or_else(|| {
                                    cadmpeg_core::CodecError::malformed(
                                        "bottom coedge index overflow",
                                    )
                                })?;
                            copy_id!(bottom_coedges[bottom_index])
                        }
                        1 => extrusion_id!(
                            CoedgeId,
                            "coedge:{}:{}:side-vertical-in",
                            profile_index,
                            next
                        ),
                        2 => copy_id!(top_coedges[index]),
                        3 => extrusion_id!(
                            CoedgeId,
                            "coedge:{}:{}:side-vertical-out",
                            profile_index,
                            index
                        ),
                        _ => continue,
                    };
                    let pcurve = add_extrusion_pcurve(
                        ctx,
                        ir,
                        annotations,
                        source_carriers,
                        &surface_id,
                        SweptPcurve {
                            id: extrusion_id!(
                                PcurveId,
                                "pcurve:{}:{}:side:{}",
                                profile_index,
                                index,
                                use_index
                            ),
                            source_offset: transform.offset,
                            geometry: line_pcurve(side_uvs[use_index][0], side_uvs[use_index][1])
                                .ok_or_else(|| {
                                cadmpeg_core::CodecError::malformed(
                                    "extrusion pcurve geometry is invalid",
                                )
                            })?,
                        },
                    )?;
                    ctx.charge_entities(1, "admit Creo model coedges")?;
                    source_carriers.admit_coedge(
                        ctx,
                        ir,
                        Coedge {
                            pcurves: vec![PcurveUse::new(pcurve)],
                            ..Coedge::new(
                                copy_id!(coedges[use_index]),
                                copy_id!(loop_id),
                                copy_id!(edge_uses[use_index].0),
                                radial_next,
                                edge_uses[use_index].1,
                            )
                        },
                    )?;
                }
                ctx.charge_entities(1, "admit Creo model faces")?;
                source_carriers.admit_face(
                    ir,
                    Face::new(
                        copy_id!(face_id),
                        copy_id!(shell_id),
                        surface_id,
                        side_sense(&sketch_geometry, entity.reversed()),
                        cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id]),
                    ),
                );
            }
        }
        ctx.charge_entities(1, "admit Creo model faces")?;
        source_carriers.admit_face(
            ir,
            Face::new(
                bottom_face,
                copy_id!(shell_id),
                bottom_surface,
                Sense::Reversed,
                cadmpeg_ir::topology::FaceLoops::unspecified(bottom_loops),
            ),
        );
        ctx.charge_entities(1, "admit Creo model faces")?;
        source_carriers.admit_face(
            ir,
            Face::new(
                top_face,
                copy_id!(shell_id),
                top_surface,
                Sense::Forward,
                cadmpeg_ir::topology::FaceLoops::unspecified(top_loops),
            ),
        );
        ctx.charge_entities(1, "admit Creo model shells")?;
        ir.geometry.shells.push(shell);
        ctx.charge_entities(1, "admit Creo model regions")?;
        ir.geometry.regions.push(Region::new(
            copy_id!(region_id),
            copy_id!(body_id),
            vec![shell_id],
        ));
        ctx.charge_entities(1, "admit Creo model bodies")?;
        source_carriers.admit_body(ir, Body::new(body_id, BodyKind::Solid))?;
        transferred = transferred.checked_add(1).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("extrusion B-rep transfer count overflow")
        })?;
    }
    Ok(transferred)
}

#[cfg(test)]
mod tests;
