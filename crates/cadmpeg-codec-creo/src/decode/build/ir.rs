// SPDX-License-Identifier: Apache-2.0
//! Container IR bootstrap and model-entity assembly.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, DecodeDepth};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::tessellation::{
    ShadedVertex, Strip, Strips, Tessellation, TessellationId, TessellationLaneError,
    TessellationMesh,
};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_ir::{Exactness, SourceObjectAssociation};

use crate::container::ContainerScan;
use crate::identity::source_object_id_checked;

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
use crate::decode::source_carriers::SourceUnitCarriers;

pub(in super::super) struct BuiltIr {
    pub(in super::super) ir: CadIr,
    pub(in super::super) annotations: cadmpeg_ir::Annotations,
    pub(in super::super) unknowns: Vec<(UnknownRecord, BTreeSet<cadmpeg_core::decode::ArenaClass>)>,
    pub(in super::super) coverage: cadmpeg_ir::report::decode::Coverage,
    pub(in super::super) brep_diagnostics: BrepTransferDiagnostics,
    /// Whether the decoder read geometry beyond unread carriers.
    pub(in super::super) transferred_geometry: bool,
    pub(in super::super) transfer_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// The source parts the build gives up, for the decode to commit after it
    /// attaches the retained records that contain them.
    pub(in super::super) given_up: Vec<GivenUpPart>,
}

pub(in super::super) fn build_container_ir(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan,
    classification: &crate::dialect::DialectClassification,
) -> Result<BuiltIr, CodecError> {
    let mut transfer_losses = Vec::new();
    let (meta, coverage) = source_meta(ctx, scan, classification, &mut transfer_losses)?;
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

/// How many stored rows name each entity.
fn entity_row_counts(entity_ids: impl Iterator<Item = u32>) -> BTreeMap<u32, usize> {
    let mut counts = BTreeMap::new();
    for entity_id in entity_ids {
        *counts.entry(entity_id).or_default() += 1;
    }
    counts
}

/// The curve and source-object identities of one reference row. A row that
/// shares its entity with another row is told apart by its offset.
fn reference_curve_identity(
    namespace: &cadmpeg_ir::ids::IdentityNamespace,
    family: &str,
    entity_id: u32,
    offset: usize,
    unique: bool,
) -> Result<(CurveId, cadmpeg_core::text::NonBlankString), CodecError> {
    Ok(if unique {
        (
            crate::identity::compose_checked::<CurveId>(namespace, entity_id)?,
            source_object_id_checked(format_args!("MdlRefInfo:{family}:{entity_id}"))?,
        )
    } else {
        (
            crate::identity::compose_checked::<CurveId>(
                namespace,
                format_args!("{entity_id}@{offset}"),
            )?,
            source_object_id_checked(format_args!("MdlRefInfo:{family}:{entity_id}@{offset}"))?,
        )
    })
}

fn admit_reference_curve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    source_carriers: &mut SourceUnitCarriers,
    id: CurveId,
    object_id: cadmpeg_core::text::NonBlankString,
    geometry: CurveGeometry,
) -> Result<(), CodecError> {
    source_carriers.admit_curve(
        ctx,
        ir,
        Curve {
            parameter_range: None,
            id,
            geometry,
            source_object: Some(SourceObjectAssociation {
                geometry_role: None,
                format: cadmpeg_ir::codec_id!("creo"),
                object_id,
                instance_path: Vec::new(),
            }),
        },
    )?;
    Ok(())
}

fn transfer_reference_lines(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), CodecError> {
    let line3d_id_counts =
        entity_row_counts(
            scan.references
                .lines
                .iter()
                .filter_map(|line| match line.kind() {
                    crate::reference::ReferenceLineKind::Line3d { entity_id, .. } => {
                        Some(*entity_id)
                    }
                    crate::reference::ReferenceLineKind::Line => None,
                }),
        );
    for line in &scan.references.lines {
        let start: [f64; 3] = line.start().get().into();
        let end: [f64; 3] = line.end().get().into();
        let direction = std::array::from_fn(|axis| end[axis] - start[axis]);
        let Some((direction, _)) = crate::vecmath::normalize_with_length(direction) else {
            continue;
        };
        let (id, object_id) = match line.kind() {
            crate::reference::ReferenceLineKind::Line => (
                crate::identity::compose_checked::<CurveId>(
                    &crate::identity::MDL_REF_INFO_LINE,
                    line.offset,
                )?,
                source_object_id_checked(format_args!("MdlRefInfo:line:{}", line.offset))?,
            ),
            crate::reference::ReferenceLineKind::Line3d { entity_id, .. } => {
                reference_curve_identity(
                    &crate::identity::MDL_REF_INFO_LINE3D,
                    "line3d",
                    *entity_id,
                    line.offset,
                    line3d_id_counts.get(entity_id) == Some(&1),
                )?
            }
        };
        annotate(
            annotations,
            &id,
            "MdlRefInfo",
            cadmpeg_core::decode::u64_from_index(line.offset),
            "reference_line",
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model curves")?;
        admit_reference_curve(
            ctx,
            ir,
            source_carriers,
            id,
            object_id,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::new(line.start(), direction),
            )),
        )?;
    }
    Ok(())
}

fn transfer_reference_circles(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), CodecError> {
    let circle_id_counts = entity_row_counts(
        scan.references
            .circles
            .iter()
            .map(|circle| circle.entity_id),
    );
    for circle in &scan.references.circles {
        let start: [f64; 3] = circle.start().get().into();
        let center: [f64; 3] = circle.center().get().into();
        let radial = std::array::from_fn(|axis| start[axis] - center[axis]);
        let Some((reference, _)) = crate::vecmath::normalize_with_length(radial) else {
            continue;
        };
        let (id, object_id) = reference_curve_identity(
            &crate::identity::MDL_REF_INFO_ARC_Z,
            "arc_z",
            circle.entity_id,
            circle.offset,
            circle_id_counts.get(&circle.entity_id) == Some(&1),
        )?;
        annotate(
            annotations,
            &id,
            "MdlRefInfo",
            cadmpeg_core::decode::u64_from_index(circle.offset),
            "reference_circle",
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model curves")?;
        let frame = cadmpeg_ir::units::OrthonormalFrame3::from_units(circle.axis(), reference)
            .ok_or_else(|| {
                CodecError::malformed(
                    "CircleCurve.axis/ref_direction must form an orthonormal frame",
                )
            })?;
        admit_reference_curve(
            ctx,
            ir,
            source_carriers,
            id,
            object_id,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::new(
                    circle.center(),
                    frame,
                    circle.radius(),
                ),
            )),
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
    let ellipse_id_counts = entity_row_counts(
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
            ellipse_id_counts.get(&ellipse.source_entity_id) == Some(&1),
        )?;
        annotate(
            annotations,
            &id,
            "MdlRefInfo",
            cadmpeg_core::decode::u64_from_index(ellipse.offset),
            "reference_ellipse",
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model curves")?;
        admit_reference_curve(
            ctx,
            ir,
            source_carriers,
            id,
            object_id,
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
                cadmpeg_ir::geometry::analytic::EllipseCurve::try_from_parts(
                    ellipse.center(),
                    cadmpeg_ir::units::OrthonormalFrame3::from_units(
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
) -> Result<(), CodecError> {
    let length_scale = scan
        .framing
        .principal_unit
        .and_then(crate::legacy::PrincipalUnitSystem::length_scale_mm);
    for strip in &scan.primitives.triangle_strips {
        let id: TessellationId = crate::identity::compose_checked(
            &cadmpeg_ir::identity_namespace!("creo", "solid_primdata", "tessellation"),
            strip.offset,
        )?;
        annotate(
            annotations,
            &id,
            "SolidPrimdata",
            cadmpeg_core::decode::u64_from_index(strip.offset),
            "display_triangle_strip",
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model tessellations")?;
        let vertex_size = if strip.normals().is_some() {
            std::mem::size_of::<ShadedVertex<FinitePoint3, FiniteVector3>>()
        } else {
            std::mem::size_of::<FinitePoint3>()
        };
        let Some(vertex_bytes) = cadmpeg_core::decode::u64_from_index(strip.positions().len())
            .checked_mul(cadmpeg_core::decode::u64_from_index(vertex_size))
        else {
            return Err(display_strip_error(
                strip.offset,
                "vertex storage size overflows",
            ));
        };
        ctx.retain_bytes(vertex_bytes, "retain Creo display tessellation vertices")?;
        let mut positions = Vec::new();
        for position in strip.positions() {
            let mut point = Point3::from(position.get());
            if let Some(scale) = length_scale {
                point = Point3::new(
                    point.x * scale.get(),
                    point.y * scale.get(),
                    point.z * scale.get(),
                );
                if !point.is_finite() {
                    return Err(CodecError::NotImplemented(format!(
                        "SolidPrimdata display triangle strip at byte {} has a vertex \
                         that cannot be represented in millimeters",
                        strip.offset
                    )));
                }
            }
            let Some(point) = FinitePoint3::new(point) else {
                return Err(display_strip_error(
                    strip.offset,
                    "vertices contain a non-finite coordinate",
                ));
            };
            positions.push(point);
        }
        let mesh = if let Some(normals) = strip.normals() {
            let mut rows = Vec::new();
            for (position, normal) in positions.into_iter().zip(normals) {
                let Some(normal) = FiniteVector3::new(Vector3::from(normal.get())) else {
                    return Err(display_strip_error(
                        strip.offset,
                        "normals contain a non-finite coordinate",
                    ));
                };
                rows.push(ShadedVertex { position, normal });
            }
            let Some(strips) = admitted_display_strips(rows, strip.strip_lengths()) else {
                return Err(display_strip_error(
                    strip.offset,
                    TessellationLaneError::Strips {
                        spans: strip.strip_lengths().len(),
                    },
                ));
            };
            TessellationMesh::ShadedStrips { strips }
        } else {
            // An absent normal lane is an unshaded strip set.
            let Some(strips) = admitted_display_strips(positions, strip.strip_lengths()) else {
                return Err(display_strip_error(
                    strip.offset,
                    TessellationLaneError::Strips {
                        spans: strip.strip_lengths().len(),
                    },
                ));
            };
            TessellationMesh::Strips { strips }
        };
        let tessellation = match Tessellation::from_parts(id, mesh, Vec::new()) {
            Ok(tessellation) => tessellation,
            Err(error) => return Err(display_strip_error(strip.offset, error)),
        };
        ir.model.tessellations.push(tessellation);
    }
    Ok(())
}

fn transfer_datum_plane_surfaces(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), CodecError> {
    for plane in &scan.planes.datums {
        let normal = plane.plane().normal();
        let id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::ACTDATUM_SURFACE,
            plane.id,
        )?;
        annotate(
            annotations,
            &id,
            "ActDatums",
            cadmpeg_core::decode::u64_from_index(plane.offset_in_payload),
            "datum_plane_outline",
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model surfaces")?;
        source_carriers.admit_surface(
            ctx,
            ir,
            Surface {
                id,
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(
                            normal[0] * plane.plane().offset(),
                            normal[1] * plane.plane().offset(),
                            normal[2] * plane.plane().offset(),
                        ),
                        Vector3::from(normal),
                        cadmpeg_ir::geometry::derive_reference_direction(Vector3::from(normal)),
                    )
                    .map_err(CodecError::malformed)?,
                )),
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("creo"),
                    object_id: source_object_id_checked(format_args!("ActDatums:{}", plane.id))?,
                    instance_path: Vec::new(),
                }),
            },
        )?;
    }
    Ok(())
}

fn transfer_placed_plane_surfaces_into_ir(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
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
        source_carriers,
    )
}

/// Places the planes of positional and outline candidates. A complete
/// first-instance prototype chart takes precedence over the neutral chart of
/// an outline that places the same plane; the prototype stage places it.
fn transfer_placed_planes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    prototype_frames: &BTreeMap<u32, super::super::surfaces::prototypes::PrototypeLocalFrame>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<(), CodecError> {
    let namespaces = super::super::surfaces::NativeSurfaceNamespaces::new(scan);
    for frame in &scan.planes.local_systems {
        if frame.frame().cross_overflow {
            return Err(CodecError::NotImplemented(format!(
                "Creo plane local system at byte {} has a cross product outside \
                 the representable range",
                frame.offset
            )));
        }
    }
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
        if ir.geometry.surfaces.iter().any(|surface| surface.id == id) {
            continue;
        }
        let positional = scan
            .planes
            .positional_frames
            .iter()
            .any(|plane| plane.surface_id == surface_id && plane.offset == offset);
        let outline = !positional
            && scan
                .planes
                .outlines
                .iter()
                .any(|outline| outline.surface_id == surface_id && outline.offset == offset);
        if outline
            && prototype_frames.get(&surface_id).is_some_and(|frame| {
                super::super::surfaces::prototypes::frame_places_plane(
                    *frame,
                    plane.origin,
                    plane.normal,
                )
            })
        {
            continue;
        }
        let tag = if positional {
            "plane_positional_corner_frame"
        } else if outline {
            "plane_outline_held_coordinate"
        } else {
            "plane_local_system"
        };
        annotate(
            annotations,
            &id,
            section_name,
            cadmpeg_core::decode::u64_from_index(offset),
            tag,
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model surfaces")?;
        source_carriers.admit_surface(
            ctx,
            ir,
            Surface {
                id,
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::from(plane.origin),
                        Vector3::from(plane.normal),
                        Vector3::from(u_axis),
                    )
                    .map_err(CodecError::malformed)?,
                )),
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("creo"),
                    object_id: source_object_id_checked(format_args!(
                        "{section_name}:{surface_id}"
                    ))?,
                    instance_path: Vec::new(),
                }),
            },
        )?;
    }
    Ok(())
}

/// Build source metadata, preserved geometry records, and transferred entities.
pub(in super::super) fn build_ir(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan,
    classification: &crate::dialect::DialectClassification,
) -> Result<BuiltIr, CodecError> {
    let mut transfer_losses = Vec::new();
    let (meta, mut coverage) = source_meta(ctx, scan, classification, &mut transfer_losses)?;
    let mut ir = CadIr::decoded(meta);
    let mut annotations = AnnotationBuilder::new();
    let length_scale_mm = scan
        .framing
        .principal_unit
        .and_then(crate::legacy::PrincipalUnitSystem::length_scale_mm);
    let mut source_carriers = SourceUnitCarriers::new(length_scale_mm);
    // The native arenas restate scanned records for a design-depth reader; no
    // stage of the decode reads them back, so a geometry decode omits them.
    let native_arenas = ctx.depth() >= DecodeDepth::Design;
    if native_arenas {
        emit_legacy_arenas(ctx, token, scan, &mut ir, &mut annotations)?;
    }
    let unknowns = preserve_passthrough_sections(ctx, scan, &mut annotations)?;
    if native_arenas {
        emit_reference_arenas(ctx, token, scan, &mut ir, &mut annotations)?;
    }
    transfer_reference_lines(ctx, scan, &mut ir, &mut annotations, &mut source_carriers)?;
    transfer_reference_circles(ctx, scan, &mut ir, &mut annotations, &mut source_carriers)?;
    transfer_reference_ellipses(ctx, scan, &mut ir, &mut annotations, &mut source_carriers)?;
    transfer_display_tessellations(ctx, scan, &mut ir, &mut annotations)?;
    transfer_datum_plane_surfaces(ctx, scan, &mut ir, &mut annotations, &mut source_carriers)?;
    transfer_placed_plane_surfaces_into_ir(
        ctx,
        scan,
        &mut ir,
        &mut annotations,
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
    let mut given_up = super::super::assembly::give_up_unread_tables(ctx, scan)?;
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
    if native_arenas {
        attach_expanded_sections(ctx, token, scan, &mut ir, &mut annotations)?;
    }
    emit_geometry_arenas(
        ctx,
        token,
        scan,
        &mut ir,
        &mut annotations,
        &brep_diagnostics,
        &mut transfer_losses,
    )?;
    let length_unit_conflict = scan.framing.unit_heap_conflict.as_ref();
    if (length_scale_mm.is_none() || length_unit_conflict.is_some())
        && (!ir.geometry.vertices.is_empty()
            || !ir.geometry.curves.is_empty()
            || !ir.geometry.surfaces.is_empty()
            || !ir.model.tessellations.is_empty()
            || !source_carriers.sections().is_empty()
            || ir
                .model
                .occurrences
                .iter()
                .any(|occurrence| occurrence.transform.is_some()))
    {
        let message = match length_unit_conflict {
            Some(conflict) => format!(
                "The model length unit has conflicting readings: {}; length values use the stored scale",
                conflict.disagreement()
            ),
            None => "The model length unit is unread; length values are interpreted as millimetres"
                .to_owned(),
        };
        transfer_losses.push(crate::loss::CreoLossCode::GeometryLengthUnitAssumed.note(message));
    }
    collect_feature_coverage(
        scan,
        source_carriers.features(),
        geometry_generator_feature_count,
        &mut coverage,
    );
    let definition = crate::decode::root_definition(ctx, &mut ir)?.id.clone();
    ir.model.product_definitions.sort_by(|a, b| a.id.cmp(&b.id));
    if ctx.depth() >= DecodeDepth::Design {
        cadmpeg_ir::design::projection::project_layer(
            ctx,
            &cadmpeg_ir::codec_id!("creo"),
            &mut ir,
            &mut transfer_losses,
            |ir, losses| {
                super::design_v11::project(ctx, scan, &source_carriers, ir, &definition, losses)
            },
        )?;
        super::design_v11::mark_inferred(scan, &source_carriers, &ir, &mut annotations)?;
    }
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

#[cfg(test)]
mod tests;
