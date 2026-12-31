// SPDX-License-Identifier: Apache-2.0
//! Active boundary planes whose source chain continues in visible geometry.

use crate::surface::{PlaneLocalSystem, SurfaceParameterRecord, SurfaceRow};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

#[derive(Debug, Clone)]
pub(crate) struct BoundaryPlane {
    pub(crate) row: SurfaceRow,
    pub(crate) parameter: SurfaceParameterRecord,
    pub(crate) local_system: Option<PlaneLocalSystem>,
    pub(crate) admitted: bool,
}

impl BoundaryPlane {
    pub(crate) fn mark_admitted(
        planes: &mut [Self],
        visible: &[SurfaceRow],
        nonvisible: &[SurfaceRow],
        cylinders: &[crate::datum::DatumCylinder],
    ) {
        let unique_peers = cadmpeg_core::decode::unique_keys(planes.iter().map(|p| p.row.id));
        let unique_visible = crate::uniqueness::UniqueById::new(visible, |row| row.id);
        let visible_ids: std::collections::BTreeSet<_> = visible.iter().map(|row| row.id).collect();
        let nonvisible_ids: std::collections::BTreeSet<_> =
            nonvisible.iter().map(|row| row.id).collect();
        let cylinder_ids: std::collections::BTreeSet<_> =
            cylinders.iter().map(|cylinder| cylinder.id).collect();
        for plane in planes {
            plane.admitted = plane.row.id != 0
                && plane.row.feature_id != 0
                && plane.row.kind == crate::surface::SurfaceKind::Plane
                && plane.row.boundary_type == crate::surface::BoundaryType::Code00
                && plane.row.next_surface != 0
                && plane.parameter.surface_id == plane.row.id
                && plane.parameter.offset == plane.row.offset
                && unique_peers.contains(&plane.row.id)
                && !nonvisible_ids.contains(&plane.row.id)
                && !cylinder_ids.contains(&plane.row.id)
                && plane
                    .local_system
                    .as_ref()
                    .is_some_and(PlaneLocalSystem::has_complete_frame)
                && unique_visible
                    .get(plane.row.next_surface)
                    .is_some_and(|next| next.feature_id == plane.row.feature_id)
                && !visible_ids.contains(&plane.row.id);
        }
    }

    pub(crate) fn shift_offsets(&mut self, base: usize) {
        add_offset(&mut self.row.offset, base);
        add_offset(&mut self.parameter.offset, base);
        add_offset(&mut self.parameter.body_offset, base);
        if let Some(frame) = &mut self.local_system {
            add_offset(&mut frame.offset, base);
            add_offset(&mut frame.row_offset, base);
        }
    }
}

fn add_offset(offset: &mut usize, base: usize) {
    let shifted = offset.checked_add(base);
    assert!(shifted.is_some(), "Creo section offset overflow");
    if let Some(shifted) = shifted {
        *offset = shifted;
    }
}

pub(crate) fn scan(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<BoundaryPlane>, CodecError> {
    let all_rows: Vec<_> = crate::surface::counted_row_bounds(payload)
        .into_iter()
        .map(|(row, _)| row)
        .collect();
    let rows = all_rows
        .iter()
        .filter(|row| {
            row.kind == crate::surface::SurfaceKind::Plane
                && row.boundary_type == crate::surface::BoundaryType::Code00
                && row.next_surface != 0
        })
        .cloned()
        .collect::<Vec<_>>();
    let cache = crate::scalar::ScalarCache::from_section(payload);
    // No prototype states the body of a plane row.
    let parameters = crate::surface::parameter_records_for_rows_cached(
        ctx,
        &cache,
        payload,
        &rows,
        &[],
        None,
        losses,
    )?;
    let systems = crate::surface::plane_local_systems_for_rows_with_parameters_cached(
        ctx,
        &cache,
        payload,
        &rows,
        &parameters,
        losses,
    )?;
    let unique_rows = crate::uniqueness::UniqueById::new(&all_rows, |row| row.id);
    let unique_parameters =
        crate::uniqueness::UniqueById::new(&parameters, |record| record.surface_id);
    let mut result = Vec::new();
    for row in &rows {
        if row.id == 0 || row.feature_id == 0 {
            losses.push(
                crate::loss::CreoLossCode::ActiveBoundaryPlaneUnresolved.note(format!(
                    "ActDatums plane {} at byte {} requires a nonzero identity and feature owner",
                    row.id, row.offset
                )),
            );
            continue;
        }
        if unique_rows.get(row.id).is_none() {
            losses.push(
                crate::loss::CreoLossCode::ActiveBoundaryPlaneUnresolved.note(format!(
                    "ActDatums plane {} at byte {} has an ambiguous source row",
                    row.id, row.offset
                )),
            );
            continue;
        }
        let Some(parameter) = unique_parameters.get(row.id) else {
            losses.push(
                crate::loss::CreoLossCode::ActiveBoundaryPlaneUnresolved.note(format!(
                    "ActDatums plane {} at byte {} has no unique parameter body",
                    row.id, row.offset
                )),
            );
            continue;
        };
        let frames = systems
            .iter()
            .filter(|frame| frame.surface_id == row.id && frame.row_offset == row.offset);
        let local_system = cadmpeg_core::decode::exactly_one(frames).cloned();
        result.push(BoundaryPlane {
            row: row.clone(),
            parameter: parameter.clone(),
            local_system,
            admitted: false,
        });
    }
    Ok(result)
}
