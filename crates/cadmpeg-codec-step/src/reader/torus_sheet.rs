// SPDX-License-Identifier: Apache-2.0
//! Sheet selection for spindle `TOROIDAL_SURFACE` carriers from the bounding
//! edges of the faces on them.

use super::step_instance_id;
use crate::ids::{self, kind};
use crate::loss::StepLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::torus_sheet::{spindle_sheet_selections, Sheet};
use cadmpeg_ir::geometry::ProceduralSurface;
use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::report::loss::LossNote;

pub(super) fn select_spindle_sheets(
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut selections = Vec::new();
    for selection in spindle_sheet_selections(ir, ctx)? {
        let surface_id = selection.surface;
        match selection.sheet {
            Ok(sheet) => {
                if let Some(reason) = selection.assumption {
                    losses.push(StepLossCode::TorusSheetAssumed.note(format!(
                        "TOROIDAL_SURFACE {surface_id} is assumed to be the nearer, {} sheet: \
                         {reason}",
                        sheet.name()
                    )));
                }
                selections.push((surface_id, sheet));
            }
            Err(reason) => losses.push(StepLossCode::TorusSheetUnresolved.note(format!(
                "TOROIDAL_SURFACE {surface_id} (major radius {:.6e}, minor radius {:.6e}) \
                 is a spindle torus and carries no sheet selection: {reason}",
                selection.major, selection.minor
            ))),
        }
    }
    for (surface, sheet) in selections {
        attach(ir, &surface, sheet, losses)?;
    }
    Ok(())
}

fn attach(
    ir: &mut CadIr,
    surface: &SurfaceId,
    sheet: Sheet,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(step_id) = step_instance_id(surface.as_str()) else {
        return Ok(());
    };
    let procedural = ProceduralSurface::new(
        ProceduralSurfaceId::from(ids::construction(kind!("degenerate_torus"), step_id)),
        ProceduralSurfaceDefinition::DegenerateTorus {
            select_outer: sheet.select_outer(),
        },
        None,
    );
    if let Err(error) = ir
        .geometry
        .add_procedural_surfaces(vec![(surface.clone(), procedural)])?
    {
        losses.push(StepLossCode::TorusSheetUnresolved.note(format!(
            "TOROIDAL_SURFACE {surface}: the {} sheet selection was refused: {error}",
            sheet.name()
        )));
    }
    Ok(())
}
