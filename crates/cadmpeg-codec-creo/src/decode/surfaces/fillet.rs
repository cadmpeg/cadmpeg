// SPDX-License-Identifier: Apache-2.0
//! Transfer of decoded type-41 (`0x29`, `fillet_srf`) surfaces into IR.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::{AnnotationBuilder, Exactness, SourceObjectAssociation};

use crate::container::ContainerScan;
use crate::surface::{unique_surface_parameter, SurfaceKind};

use super::super::coverage::source_section_ref;
use super::super::native::annotate;
use super::super::source_carriers::SourceUnitCarriers;
use super::super::sweep::nurbs::rolling_ball_fillet_nurbs_surface;

/// Transfer decoded `fillet_srf` (`0x29`) visible surface rows as rational
/// rolling-ball NURBS surfaces.
pub(in super::super) fn transfer_fillet_surfaces(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, CodecError> {
    let mut transferred = 0;
    for row in crate::identity::uniquely_identified_rows(&scan.surfaces.rows, |row| row.id) {
        if row.kind != SurfaceKind::Fillet {
            continue;
        }
        let Some(record) = unique_surface_parameter(&scan.surfaces.parameters, row.id) else {
            continue;
        };
        let Some(carrier) = record.positional_fillet_carrier() else {
            continue;
        };
        let id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            row.id,
        )?;
        if ir.geometry.surfaces.iter().any(|surface| surface.id == id) {
            continue;
        }
        let Some(nurbs) = rolling_ball_fillet_nurbs_surface(ctx, carrier)? else {
            continue;
        };
        let annotation_kind = match record.boundary {
            crate::surface::SurfaceBodyBoundary::NamedRecord => "prototype_fillet_surface",
            _ => "positional_fillet_surface",
        };
        annotate(
            annotations,
            &id,
            source_section_ref(scan, row.offset),
            cadmpeg_core::decode::u64_from_index(row.offset),
            annotation_kind,
            Exactness::Derived,
        )?;
        ctx.charge_entities(1, "admit Creo model surfaces")?;
        source_carriers.admit_surface(
            ctx,
            ir,
            Surface {
                id,
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: cadmpeg_ir::codec_id!("creo"),
                    object_id: crate::identity::source_object_id_checked(format_args!(
                        "VisibGeom:{}",
                        row.id
                    ))?,
                    instance_path: Vec::new(),
                }),
            },
        )?;
        transferred += 1;
    }
    Ok(transferred)
}
