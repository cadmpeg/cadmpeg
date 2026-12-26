// SPDX-License-Identifier: Apache-2.0
//! Projection of Vectorworks document preview images, sheet layers, viewports,
//! text, dimensions, callouts, saved views, styles, worksheets, and bitmaps.

mod annotations;
mod drawings;
pub(crate) mod offsets;
mod preview;
mod resources;

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;

use crate::records::RecordTree;
use crate::tables::DocumentTables;

/// Shared context for all `sheets`-slice projections.
pub(crate) struct ProjectEnv<'a, 'b> {
    pub(crate) ctx: &'a DecodeContext<'b>,
    pub(crate) token: NativeToken,
    pub(crate) tree: &'a RecordTree<'b>,
    pub(crate) tables: &'a DocumentTables,
    pub(crate) embedded_119_records: &'a BTreeSet<u32>,
    pub(crate) format_version: u32,
    pub(crate) work: &'a WorkBudget,
}

/// Run all `sheets`-slice projections against the shared `tree` and `tables`.
pub(crate) fn project(
    env: &ProjectEnv<'_, '_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    preview::emit_preview(env.ctx, env.tree, ir, losses);
    let drawings_index = drawings::emit_drawings(
        env.ctx,
        env.tree,
        env.tables,
        env.format_version,
        env.work,
        ir,
        losses,
    )?;
    annotations::emit_annotations(
        env.ctx,
        env.tree,
        env.tables,
        &drawings_index,
        env.format_version,
        ir,
        losses,
    )?;
    resources::emit_resources(
        &resources::ResourceEnv {
            ctx: env.ctx,
            token: env.token,
            tree: env.tree,
            tables: env.tables,
            drawings: &drawings_index,
            embedded_119_records: env.embedded_119_records,
            format_version: env.format_version,
        },
        ir,
        losses,
    );
    Ok(())
}

#[cfg(test)]
mod tests;
