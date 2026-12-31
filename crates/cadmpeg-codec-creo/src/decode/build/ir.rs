// SPDX-License-Identifier: Apache-2.0
//! Container IR bootstrap and model-entity assembly.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, DecodeDepth};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::{
    ShadedVertex, Strip, Strips, Tessellation, TessellationLaneError, TessellationMesh,
};
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_ir::Exactness;

use crate::container::ContainerScan;

use super::super::expanded::attach_expanded_sections;
use super::super::native::annotate;
use super::super::surfaces::brep::BrepTransferDiagnostics;
use super::arenas::{emit_geometry_arenas, emit_reference_arenas};
use super::coverage::collect_feature_coverage;
use super::ir_features::{emit_model_features, finish_feature_transfers};
use super::ir_geometry::transfer_and_record_scanned_geometry;
use super::meta::source_meta;
use super::passthrough::{emit_legacy_arenas, preserve_passthrough_sections};
use super::report::has_transferred_geometry;
use crate::decode::analytic::planes::placed_plane_surfaces;
use crate::decode::source_carriers::{CarrierRecord, SourceUnitCarriers};
use crate::loss::CreoLossCode;
use crate::vecmath::dot;

pub(in super::super) struct BuiltIr {
    pub(in super::super) ir: CadIr,
    pub(in super::super) annotations: cadmpeg_ir::Annotations,
    pub(in super::super) unknowns: Vec<UnknownRecord>,
    pub(in super::super) coverage: cadmpeg_ir::report::decode::Coverage,
    pub(in super::super) brep_diagnostics: BrepTransferDiagnostics,
    pub(in super::super) transferred_geometry: bool,
    pub(in super::super) transfer_losses: Vec<LossNote>,
    pub(in super::super) given_up: Vec<GivenUpPart>,
}

pub(in super::super) fn build_container_ir(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan,
    classification: &crate::dialect::DialectClassification,
) -> Result<BuiltIr, CodecError> {
    let mut transfer_losses = Vec::new();
    let (meta, coverage, _) = source_meta(ctx, scan, classification, &mut transfer_losses)?;
    let mut ir = CadIr::decoded(meta);
    let mut annotations = AnnotationBuilder::new();
    emit_legacy_arenas(ctx, token, scan, &mut ir, &mut annotations)?;
    let unknowns = preserve_passthrough_sections(ctx, scan, &mut annotations)?;
    attach_expanded_sections(ctx, token, scan, &mut ir, &mut annotations)?;
    Ok(BuiltIr {
        ir,
        annotations: annotations.build(),
        unknowns,
        coverage,
        brep_diagnostics: BrepTransferDiagnostics::default(),
        transferred_geometry: false,
        transfer_losses,
        given_up: Vec::new(),
    })
}

/// The identity of a reference curve and the name of its entity in the source.
/// A row whose entity id is not unique is named with its offset.
fn reference_curve_identity(
    namespace: &cadmpeg_ir::ids::IdentityNamespace,
    family: &str,
    entity_id: u32,
    offset: usize,
    unique: bool,
) -> Result<(CurveId, String), CodecError> {
    let row = if unique {
        entity_id.to_string()
    } else {
        format!("{entity_id}@{offset}")
    };
    Ok((
        crate::identity::compose_checked::<CurveId>(namespace, &row)?,
        format!("MdlRefInfo:{family}:{row}"),
    ))
}

fn transfer_reference_lines(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), CodecError> {
    let unique_line3d_ids =
        cadmpeg_core::decode::unique_keys(scan.references.lines.iter().filter_map(|line| {
            match line.kind() {
                crate::reference::ReferenceLineKind::Line3d { entity_id, .. } => Some(*entity_id),
                crate::reference::ReferenceLineKind::Line => None,
            }
        }));
    for line in &scan.references.lines {
        let start: [f64; 3] = line.start().get().into();
        let end: [f64; 3] = line.end().get().into();
        let direction = std::array::from_fn(|axis| end[axis] - start[axis]);
        let Some((direction, _)) = crate::vecmath::normalize_with_length(direction) else {
            losses.push(CreoLossCode::ReferenceRowUnread.note(format!(
                "MdlRefInfo reference line at byte {} has a degenerate direction and was skipped",
                line.offset
            )));
            continue;
        };
        let (id, object_id) = match line.kind() {
            crate::reference::ReferenceLineKind::Line => (
                crate::identity::compose_checked::<CurveId>(
                    &crate::identity::MDL_REF_INFO_LINE,
                    line.offset,
                )?,
                format!("MdlRefInfo:line:{}", line.offset),
            ),
            crate::reference::ReferenceLineKind::Line3d { entity_id, .. } => {
                reference_curve_identity(
                    &crate::identity::MDL_REF_INFO_LINE3D,
                    "line3d",
                    *entity_id,
                    line.offset,
                    unique_line3d_ids.contains(entity_id),
                )?
            }
        };
        source_carriers.admit_row_curve(
            ctx,
            ir,
            annotations,
            id,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::new(line.start(), direction),
            )),
            CarrierRecord {
                section: "MdlRefInfo",
                offset: line.offset,
                tag: "reference_line",
                object: format_args!("{object_id}"),
            },
        )?;
    }
    Ok(())
}

fn transfer_reference_circles(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), CodecError> {
    let unique_circle_ids = cadmpeg_core::decode::unique_keys(
        scan.references
            .circles
            .iter()
            .map(|circle| circle.entity_id),
    );
    for circle in &scan.references.circles {
        let start: [f64; 3] = circle.start().get().into();
        let center: [f64; 3] = circle.center().get().into();
        let radial: [f64; 3] = std::array::from_fn(|axis| start[axis] - center[axis]);
        let normal: [f64; 3] = (*circle.axis().as_raw()).into();
        let height = dot(radial, normal);
        let radial = std::array::from_fn(|axis| radial[axis] - height * normal[axis]);
        let Some((reference, _)) = crate::vecmath::normalize_with_length(radial) else {
            losses.push(CreoLossCode::ReferenceRowUnread.note(format!(
                "MdlRefInfo reference circle {} at byte {} has a degenerate radial vector and was skipped",
                circle.entity_id, circle.offset
            )));
            continue;
        };
        let (id, object_id) = reference_curve_identity(
            &crate::identity::MDL_REF_INFO_ARC_Z,
            "arc_z",
            circle.entity_id,
            circle.offset,
            unique_circle_ids.contains(&circle.entity_id),
        )?;
        let frame = cadmpeg_ir::scalar::OrthonormalFrame3::from_units(circle.axis(), reference)
            .ok_or_else(|| {
                CodecError::malformed(
                    "CircleCurve.axis/ref_direction must form an orthonormal frame",
                )
            })?;
        source_carriers.admit_row_curve(
            ctx,
            ir,
            annotations,
            id,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::new(
                    circle.center(),
                    frame,
                    circle.radius(),
                ),
            )),
            CarrierRecord {
                section: "MdlRefInfo",
                offset: circle.offset,
                tag: "reference_circle",
                object: format_args!("{object_id}"),
            },
        )?;
    }
    Ok(())
}

fn transfer_reference_ellipses(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), CodecError> {
    let unique_ellipse_ids = cadmpeg_core::decode::unique_keys(
        scan.references
            .ellipses
            .iter()
            .map(|ellipse| ellipse.source_entity_id),
    );
    for ellipse in &scan.references.ellipses {
        let (id, object_id) = reference_curve_identity(
            &crate::identity::MDL_REF_INFO_CONIC,
            "conic",
            ellipse.source_entity_id,
            ellipse.offset,
            unique_ellipse_ids.contains(&ellipse.source_entity_id),
        )?;
        source_carriers.admit_row_curve(
            ctx,
            ir,
            annotations,
            id,
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
                cadmpeg_ir::geometry::analytic::EllipseCurve::try_from_parts(
                    ellipse.center(),
                    cadmpeg_ir::scalar::OrthonormalFrame3::from_units(
                        ellipse.axis(),
                        ellipse.major_direction(),
                    )
                    .ok_or_else(|| {
                        CodecError::malformed(
                            "EllipseCurve.axis/ref_direction must form an orthonormal frame",
                        )
                    })?,
                    ellipse.major_radius(),
                    ellipse.minor_radius(),
                )
                .map_err(CodecError::malformed)?,
            )),
            CarrierRecord {
                section: "MdlRefInfo",
                offset: ellipse.offset,
                tag: "reference_ellipse",
                object: format_args!("{object_id}"),
            },
        )?;
    }
    Ok(())
}

fn display_strip_error(offset: usize, detail: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(format_args!(
        "SolidPrimdata display triangle strip at byte {offset}: {detail}"
    ))
}

fn admitted_display_strips<V>(vertices: Vec<V>, spans: &[u32]) -> Option<Strips<V>> {
    let mut remaining = vertices.into_iter();
    let mut strips = Vec::new();
    for span in spans {
        let Ok(count) = usize::try_from(*span) else {
            return None;
        };
        let mut run = Vec::new();
        for _ in 0..count {
            let vertex = remaining.next()?;
            run.push(vertex);
        }
        let strip = Strip::new(run)?;
        strips.push(strip);
    }
    if remaining.next().is_some() {
        return None;
    }
    Strips::new(strips)
}

fn transfer_display_tessellations(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let length_scale = scan
        .framing
        .principal_unit
        .and_then(crate::legacy::PrincipalUnitSystem::length_scale_mm);
    'strips: for strip in &scan.primitives.triangle_strips {
        let id: TessellationId = crate::identity::compose_checked(
            &cadmpeg_ir::identity_namespace!("creo", "solid_primdata", "tessellation"),
            strip.offset,
        )?;
        ctx.charge_entities(1, "admit Creo model tessellations")?;
        let vertex_size = if strip.normals().is_some() {
            std::mem::size_of::<ShadedVertex<FinitePoint3, FiniteVector3>>()
        } else {
            std::mem::size_of::<FinitePoint3>()
        };
        let skip = |losses: &mut Vec<LossNote>, detail: String| {
            losses.push(CreoLossCode::TriangleStripUnread.note(detail));
        };
        let Some(vertex_bytes) = cadmpeg_core::decode::u64_from_index(strip.positions().len())
            .checked_mul(cadmpeg_core::decode::u64_from_index(vertex_size))
        else {
            skip(
                losses,
                display_strip_error(strip.offset, "vertex storage size overflows").to_string(),
            );
            continue;
        };
        let mut positions = Vec::new();
        for position in strip.positions() {
            let mut point = Point3::from(position.get());
            if let Some(scale) = length_scale {
                point = Point3::new(
                    point.x * scale.get(),
                    point.y * scale.get(),
                    point.z * scale.get(),
                );
            }
            let Some(point) = FinitePoint3::new(point) else {
                let reason = if length_scale.is_some() {
                    format!(
                        "SolidPrimdata display triangle strip at byte {} has a vertex \
                         that cannot be represented in millimeters",
                        strip.offset
                    )
                } else {
                    display_strip_error(strip.offset, "vertices contain a non-finite coordinate")
                        .to_string()
                };
                skip(losses, reason);
                continue 'strips;
            };
            positions.push(point);
        }
        let mesh = if let Some(normals) = strip.normals() {
            let mut rows = Vec::new();
            for (position, normal) in positions.into_iter().zip(normals) {
                let Some(normal) = FiniteVector3::new(Vector3::from(normal.get())) else {
                    skip(
                        losses,
                        display_strip_error(
                            strip.offset,
                            "normals contain a non-finite coordinate",
                        )
                        .to_string(),
                    );
                    continue 'strips;
                };
                rows.push(ShadedVertex { position, normal });
            }
            let Some(strips) = admitted_display_strips(rows, strip.strip_lengths()) else {
                skip(
                    losses,
                    display_strip_error(
                        strip.offset,
                        TessellationLaneError::Strips {
                            spans: strip.strip_lengths().len(),
                        },
                    )
                    .to_string(),
                );
                continue;
            };
            TessellationMesh::ShadedStrips { strips }
        } else {
            let Some(strips) = admitted_display_strips(positions, strip.strip_lengths()) else {
                skip(
                    losses,
                    display_strip_error(
                        strip.offset,
                        TessellationLaneError::Strips {
                            spans: strip.strip_lengths().len(),
                        },
                    )
                    .to_string(),
                );
                continue;
            };
            TessellationMesh::Strips { strips }
        };
        let tessellation = match Tessellation::from_parts(id.clone(), mesh, Vec::new()) {
            Ok(tessellation) => tessellation,
            Err(error) => {
                skip(losses, display_strip_error(strip.offset, error).to_string());
                continue;
            }
        };
        ctx.retain_bytes(vertex_bytes, "retain Creo display tessellation vertices")?;
        annotate(
            annotations,
            &id,
            "SolidPrimdata",
            cadmpeg_core::decode::u64_from_index(strip.offset),
            "display_triangle_strip",
            Exactness::Derived,
        )?;
        ir.model.tessellations.push(tessellation);
    }
    Ok(())
}

fn transfer_datum_plane_surfaces(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), CodecError> {
    let unique_ids = cadmpeg_core::decode::unique_keys(
        scan.planes
            .datums
            .iter()
            .map(|plane| plane.id)
            .chain(scan.planes.datum_frames.iter().map(|plane| plane.row.id)),
    );
    for plane in &scan.planes.datums {
        if !unique_ids.contains(&plane.id) {
            losses.push(CreoLossCode::VisibGeomSurfaceAmbiguous.note(format!(
                "ActDatums plane {} at byte {} shares its id with another plane and gives no \
                     carrier",
                plane.id, plane.offset_in_payload
            )));
            continue;
        }
        let normal = plane.plane().normal();
        let id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::ACTDATUM_SURFACE,
            plane.id,
        )?;
        let (origin, axis, reference) = plane.stored_frame().map_or_else(
            || {
                (
                    normal.map(|component| component * plane.plane().offset()),
                    normal,
                    cadmpeg_ir::scalar::reference::derive_reference_direction(Vector3::from(
                        normal,
                    )),
                )
            },
            |frame| {
                (
                    frame.origin(),
                    frame.axis(),
                    Vector3::from(frame.ref_direction()),
                )
            },
        );
        let Some(carrier) = stated_plane(
            losses,
            format_args!(
                "ActDatums plane {} at byte {}",
                plane.id, plane.offset_in_payload
            ),
            origin,
            axis,
            reference,
        ) else {
            continue;
        };
        source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            id,
            carrier,
            CarrierRecord {
                section: "ActDatums",
                offset: plane.offset_in_payload,
                tag: "datum_plane_outline",
                object: format_args!("ActDatums:{}", plane.id),
            },
        )?;
    }
    for plane in &scan.planes.datum_frames {
        if !unique_ids.contains(&plane.row.id) {
            losses.push(CreoLossCode::VisibGeomSurfaceAmbiguous.note(format!(
                "ActDatums plane {} at byte {} shares its id with another plane and gives no \
                     carrier",
                plane.row.id, plane.row.offset
            )));
            continue;
        }
        let id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::ACTDATUM_SURFACE,
            plane.row.id,
        )?;
        let Some(carrier) = stated_plane(
            losses,
            format_args!(
                "ActDatums plane {} at byte {}",
                plane.row.id, plane.row.offset
            ),
            plane.frame.origin(),
            plane.frame.axis(),
            Vector3::from(plane.frame.ref_direction()),
        ) else {
            continue;
        };
        source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            id,
            carrier,
            CarrierRecord {
                section: "ActDatums",
                offset: plane.row.offset,
                tag: "datum_plane_frame",
                object: format_args!("ActDatums:{}", plane.row.id),
            },
        )?;
    }
    Ok(())
}

/// The plane that a row states, or a loss when its values form none.
fn stated_plane(
    losses: &mut Vec<LossNote>,
    row: std::fmt::Arguments<'_>,
    origin: [f64; 3],
    normal: [f64; 3],
    u_axis: Vector3,
) -> Option<SurfaceGeometry> {
    PlaneSurface::try_new(Point3::from(origin), Vector3::from(normal), u_axis)
        .map(|plane| SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)))
        .map_err(|error| {
            losses.push(
                CreoLossCode::PlaneCarrierUnresolved
                    .note(format!("{row} forms no plane carrier: {error}")),
            );
        })
        .ok()
}

fn transfer_placed_plane_surfaces_into_ir(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), CodecError> {
    let prototype_frames =
        super::super::surfaces::prototypes::first_instance_plane_frames(ctx, scan)?;
    transfer_placed_planes(
        ctx,
        scan,
        &prototype_frames,
        ir,
        annotations,
        losses,
        source_carriers,
    )
}

fn transfer_placed_planes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    prototype_frames: &BTreeMap<u32, super::super::surfaces::prototypes::PrototypeLocalFrame>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), CodecError> {
    let namespaces = super::super::surfaces::NativeSurfaceNamespaces::new(scan);
    for frame in &scan.planes.local_systems {
        if frame.frame().cross_overflow {
            losses.push(CreoLossCode::PlaneLocalSystemUnresolved.note(format!(
                "Plane {} local system at byte {} has a cross product outside the representable \
                 range; its frame gives no plane",
                frame.surface_id, frame.offset
            )));
        }
    }
    for surface_id in crate::decode::analytic::planes::placed_plane_contradictions(scan)? {
        losses.push(CreoLossCode::PlaneLocalSystemUnresolved.note(format!(
            "Plane {surface_id} stored frame branches contradict adjacent pcurve constraints; \
             its plane remains unresolved"
        )));
    }
    let positional_keys: BTreeSet<(u32, usize)> = scan
        .planes
        .positional_frames
        .iter()
        .map(|plane| (plane.surface_id, plane.offset))
        .collect();
    let outline_keys: BTreeSet<(u32, usize)> = scan
        .planes
        .outlines
        .iter()
        .map(|outline| (outline.surface_id, outline.offset))
        .collect();
    let nonvisible_envelope_keys: BTreeSet<(u32, usize)> = scan
        .planes
        .nonvisible_envelopes
        .iter()
        .map(|envelope| (envelope.surface_id, envelope.offset))
        .collect();
    let nonvisible_frame_keys: BTreeSet<(u32, usize)> = scan
        .planes
        .nonvisible_frames
        .iter()
        .map(|stored| (stored.row.id, stored.row.offset))
        .collect();
    for (
        surface_id,
        crate::decode::analytic::planes::PlacedPlaneSurface {
            plane,
            u_axis,
            offset,
        },
    ) in placed_plane_surfaces(scan)?
    {
        let id = namespaces.surface_id(surface_id)?;
        let section_name = if namespaces.prefix(surface_id) == "creo:novisgeom:surface#" {
            "NovisGeom"
        } else {
            "VisibGeom"
        };
        let positional = positional_keys.contains(&(surface_id, offset));
        let outline = !positional && outline_keys.contains(&(surface_id, offset));
        let already_held = source_carriers.holds_surface(&id);
        let outline_assumed =
            if let Some(frame) = prototype_frames.get(&surface_id).filter(|_| outline) {
                if super::super::surfaces::prototypes::frame_places_plane(
                    *frame,
                    plane.origin,
                    plane.normal,
                ) {
                    continue;
                }
                true
            } else {
                false
            };
        let tag = if positional {
            "plane_positional_corner_frame"
        } else if outline {
            "plane_outline_held_coordinate"
        } else {
            "plane_local_system"
        };
        let envelope_assumed = section_name == "NovisGeom"
            && nonvisible_envelope_keys.contains(&(surface_id, offset))
            && !nonvisible_frame_keys.contains(&(surface_id, offset));
        let mut ignored_losses = Vec::new();
        let Some(carrier) = stated_plane(
            if already_held {
                &mut ignored_losses
            } else {
                losses
            },
            format_args!("{section_name} plane {surface_id} at byte {offset}"),
            plane.origin,
            plane.normal,
            Vector3::from(u_axis),
        ) else {
            continue;
        };
        if !source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            id.clone(),
            carrier,
            CarrierRecord {
                section: section_name,
                offset,
                tag,
                object: format_args!("{section_name}:{surface_id}"),
            },
        )? {
            continue;
        }
        if outline_assumed {
            losses.push(
                CreoLossCode::PlaneOutlineAssumed
                    .note(format!(
                "Plane {surface_id} has a prototype frame that places another plane than its \
                 outline at byte {offset}; the outline is used"
            ))
                    .with_entity(id.as_str()),
            );
        }
        if envelope_assumed {
            losses.push(crate::loss::CreoLossCode::ConstructionPlaneEnvelopeAssumed.note(format!(
                "NovisGeom plane {surface_id} at byte {offset} assumes the held outline coordinate defines its plane; the stored frame was not admitted"
            )).with_entity(id.as_str()));
        }
    }
    Ok(())
}

pub(in super::super) fn build_ir(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan,
    classification: &crate::dialect::DialectClassification,
) -> Result<BuiltIr, CodecError> {
    let mut transfer_losses = Vec::new();
    let length_scale_mm = scan
        .framing
        .principal_unit
        .and_then(crate::legacy::PrincipalUnitSystem::length_scale_mm);
    let mut source_carriers = SourceUnitCarriers::new(length_scale_mm);
    let (meta, mut coverage, resolved_sections) =
        source_meta(ctx, scan, classification, &mut transfer_losses)?;
    source_carriers.init_resolved_sections(resolved_sections);
    let mut ir = CadIr::decoded(meta);
    let mut annotations = AnnotationBuilder::new();
    let native_arenas = ctx.depth() >= DecodeDepth::Design;
    if native_arenas {
        emit_legacy_arenas(ctx, token, scan, &mut ir, &mut annotations)?;
    }
    let unknowns = preserve_passthrough_sections(ctx, scan, &mut annotations)?;
    if native_arenas {
        emit_reference_arenas(ctx, token, scan, &mut ir, &mut annotations)?;
    }
    transfer_reference_lines(
        ctx,
        scan,
        &mut ir,
        &mut annotations,
        &mut transfer_losses,
        &mut source_carriers,
    )?;
    transfer_reference_circles(
        ctx,
        scan,
        &mut ir,
        &mut annotations,
        &mut transfer_losses,
        &mut source_carriers,
    )?;
    transfer_reference_ellipses(ctx, scan, &mut ir, &mut annotations, &mut source_carriers)?;
    transfer_display_tessellations(ctx, scan, &mut ir, &mut annotations, &mut transfer_losses)?;
    transfer_datum_plane_surfaces(
        ctx,
        scan,
        &mut ir,
        &mut annotations,
        &mut transfer_losses,
        &mut source_carriers,
    )?;
    transfer_placed_plane_surfaces_into_ir(
        ctx,
        scan,
        &mut ir,
        &mut annotations,
        &mut transfer_losses,
        &mut source_carriers,
    )?;
    let brep_diagnostics = transfer_and_record_scanned_geometry(
        ctx,
        scan,
        &mut ir,
        &mut annotations,
        &mut coverage,
        &mut transfer_losses,
        &mut source_carriers,
    )?;
    transfer_losses.extend(
        super::super::analytic::pcurves::unresolved_pcurve_chart_losses(scan, &source_carriers),
    );
    let mut given_up = super::super::assembly::give_up_unread_tables(ctx, scan)?;
    super::super::drawing::transfer_drawing(
        ctx,
        scan,
        &mut ir,
        &mut annotations,
        &mut transfer_losses,
    )?;
    let geometry_generator_feature_count =
        emit_model_features(ctx, scan, &ir, &mut annotations, &mut source_carriers)?;
    let dimension_targets = super::super::pmi::transfer(
        ctx,
        scan,
        &mut ir,
        &mut annotations,
        &mut transfer_losses,
        &mut given_up,
    )?;
    super::super::pmi::tags::transfer(
        ctx,
        scan,
        &dimension_targets,
        &mut ir,
        &mut annotations,
        &mut transfer_losses,
    )?;
    finish_feature_transfers(
        ctx,
        scan,
        &mut ir,
        &mut annotations,
        &mut coverage,
        &mut source_carriers,
    )?;
    transfer_losses.extend(source_carriers.take_losses());
    if native_arenas {
        attach_expanded_sections(ctx, token, scan, &mut ir, &mut annotations)?;
    }
    transfer_losses.extend(emit_geometry_arenas(
        ctx,
        token,
        scan,
        &mut ir,
        &mut annotations,
        &brep_diagnostics,
        &mut source_carriers,
    )?);
    let blend_losses = super::design_v11::blends::settle(scan, &mut source_carriers);
    let mut design_losses = Vec::new();
    let definition = crate::decode::root_definition(ctx, &mut ir)?.id.clone();
    super::super::appearance::transfer(
        ctx,
        scan,
        &definition,
        &mut ir,
        &mut annotations,
        &mut design_losses,
    )?;
    ir.model.product_definitions.sort_by(|a, b| a.id.cmp(&b.id));
    if ctx.depth() >= DecodeDepth::Design {
        cadmpeg_ir::changes::projection::project_layer(
            ctx,
            &cadmpeg_ir::codec_id!("creo"),
            &mut ir,
            &mut design_losses,
            |ir, losses| {
                super::design_v11::project(ctx, scan, &source_carriers, ir, &definition, losses)?;
                super::super::metadata::transfer_parameters(ctx, scan, ir, losses)
            },
        )?;
        super::design_v11::mark_inferred(scan, &source_carriers, &ir, &mut annotations)?;
    }
    let has_geometry = has_resolved_datum(&ir)
        || !ir.geometry.vertices.is_empty()
        || !ir.geometry.curves.is_empty()
        || !ir.geometry.surfaces.is_empty()
        || !ir.model.tessellations.is_empty()
        || !source_carriers.sections().is_empty()
        || ir
            .model
            .occurrences
            .iter()
            .any(|occurrence| occurrence.transform.is_some());
    push_length_unit_assumed_loss(scan, &source_carriers, has_geometry, &mut transfer_losses);
    collect_feature_coverage(
        scan,
        &ir,
        source_carriers.features(),
        geometry_generator_feature_count,
        &mut coverage,
        &mut transfer_losses,
    );
    // The design projection states the assumed length unit into its own list;
    // the note above already covers it.
    design_losses.retain(|loss| loss.code != CreoLossCode::GeometryLengthUnitAssumed.kind());
    transfer_losses.extend(design_losses);
    transfer_losses.extend(blend_losses);
    let transferred_geometry = has_transferred_geometry(&ir, source_carriers.sections());
    let mut annotations = annotations.build();
    let read = source_carriers.record_ids();
    annotations.retain_records_of(&ir, |owner| !read.contains(owner));
    Ok(BuiltIr {
        ir,
        annotations,
        unknowns,
        coverage,
        brep_diagnostics,
        transferred_geometry,
        transfer_losses,
        given_up,
    })
}

/// Whether a datum step states a resolved position.
fn has_resolved_datum(ir: &CadIr) -> bool {
    ir.design.features.iter().any(|feature| {
        let FeatureOperation::Datum(datum) = &feature.definition.operation else {
            return false;
        };
        match &datum.element {
            DatumElement::Plane(plane) => plane.resolved.is_some(),
            DatumElement::Frame(frame) => frame.resolved.is_some(),
            DatumElement::Axis(axis) => axis.resolved.is_some(),
            DatumElement::Points(points) => points.iter().any(|point| point.resolved.is_some()),
        }
    })
}

pub(super) fn push_length_unit_assumed_loss(
    scan: &ContainerScan,
    carriers: &SourceUnitCarriers,
    has_geometry: bool,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    if losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::GeometryLengthUnitAssumed.kind())
    {
        return;
    }
    let has_length_parameters = carriers.parameters().iter().any(|parameter| {
        matches!(
            parameter.reading,
            Some(crate::decode::parameter::ParameterReading::Length(_))
        )
    });
    if !has_geometry && !has_length_parameters {
        return;
    }
    let message = if let Some(conflict) = scan.framing.unit_heap_conflict.as_ref() {
        format!(
            "The model length unit has conflicting readings: {}; length values use the stored scale",
            conflict.disagreement()
        )
    } else if scan.framing.binary_unit_conflict {
        "The model binary length unit declarations conflict; length values are interpreted as millimetres"
            .to_owned()
    } else if scan.framing.principal_unit.is_some() || carriers.length_scale_mm().is_some() {
        return;
    } else {
        "The model length unit is unread; length values are interpreted as millimetres".to_owned()
    };
    losses.push(CreoLossCode::GeometryLengthUnitAssumed.note(message));
}

#[cfg(test)]
mod tests;
