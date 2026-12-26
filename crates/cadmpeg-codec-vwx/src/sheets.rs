// SPDX-License-Identifier: Apache-2.0
//! Projection of Vectorworks document preview images, sheet layers, viewports,
//! text, dimensions, callouts, saved views, styles, worksheets, and bitmaps.

mod annotations;
mod drawings;
mod offsets;
mod preview;
mod resources;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::records::RecordTree;
use crate::tables::DocumentTables;

/// Run all `sheets`-slice projections against the shared `tree` and `tables`.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    tree: &RecordTree<'_>,
    tables: &DocumentTables,
    format_version: u32,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    preview::emit_preview(ctx, tree, ir, losses);
    let drawings_index = drawings::emit_drawings(ctx, tree, tables, format_version, ir, losses)?;
    annotations::emit_annotations(
        ctx,
        tree,
        tables,
        &drawings_index,
        format_version,
        ir,
        losses,
    )?;
    resources::emit_resources(
        &resources::ResourceEnv {
            ctx,
            token,
            tree,
            tables,
            drawings: &drawings_index,
            format_version,
        },
        ir,
        losses,
    );
    Ok(())
}

#[cfg(test)]
mod tests;
