// SPDX-License-Identifier: Apache-2.0
//! Transfer of decoded type-41 (`0x29`, `fillet_srf`) surfaces into IR.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::AnnotationBuilder;

use crate::container::ContainerScan;
use crate::surface::SurfaceKind;

use super::super::coverage::source_section_ref;
use super::super::source_carriers::{CarrierRecord, SourceUnitCarriers};
use super::super::sweep::nurbs::rolling_ball_fillet_nurbs_surface;
use crate::uniqueness::UniqueById;

/// Transfer decoded `fillet_srf` (`0x29`) visible surface rows as rational
/// rolling-ball NURBS surfaces.
pub(in super::super) fn transfer_fillet_surfaces(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    source_carriers: &mut SourceUnitCarriers,
) -> Result<usize, CodecError> {
    let parameters = UniqueById::new(&scan.surfaces.parameters, |record| record.surface_id);
    let mut transferred = 0_usize;
    for row in crate::identity::uniquely_identified_rows(&scan.surfaces.rows, |row| row.id) {
        if row.kind != SurfaceKind::Fillet {
            continue;
        }
        let Some(record) = parameters.get(row.id) else {
            continue;
        };
        let Some(carrier) = record.positional_fillet_carrier() else {
            continue;
        };
        let id = crate::identity::compose_checked::<SurfaceId>(
            &crate::identity::VISIBGEOM_SURFACE,
            row.id,
        )?;
        let Some(nurbs) = rolling_ball_fillet_nurbs_surface(ctx, carrier)? else {
            continue;
        };
        let annotation_kind = match record.boundary {
            crate::surface::SurfaceBodyBoundary::NamedRecord => "prototype_fillet_surface",
            _ => "positional_fillet_surface",
        };
        if source_carriers.admit_row_surface(
            ctx,
            ir,
            annotations,
            id,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
            CarrierRecord {
                section: source_section_ref(scan, row.offset),
                offset: row.offset,
                tag: annotation_kind,
                object: format_args!("VisibGeom:{}", row.id),
            },
        )? {
            transferred = transferred.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Creo fillet surface transfer count overflows")
            })?;
        }
    }
    Ok(transferred)
}
