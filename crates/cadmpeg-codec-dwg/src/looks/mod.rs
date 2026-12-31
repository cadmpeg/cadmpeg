// SPDX-License-Identifier: Apache-2.0
//! `AutoCAD` `.dwg` appearance, color resolution, line types, materials,
//! visual styles, lights, sun, render settings, views, UCS, cameras, raster
//! images, wipeouts, underlays, OLE objects, and point cloud references.

pub(crate) mod map;
pub(crate) mod palette;
pub(crate) mod parse;
pub(crate) mod types;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::{NativeRecord, NativeToken};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::model::DwgDatabase;

/// Maps `looks`-owned assets, appearances, media wire bodies, and native
/// arenas from `db` into `ir`, skipping duplicates owned by `structure` and
/// `curves`.
pub(crate) fn apply_looks(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    db: &DwgDatabase,
    preview_image: Option<(&str, &str, &[u8])>,
    display_only: &std::collections::BTreeSet<u64>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    map::apply(ctx, token, db, preview_image, display_only, ir, losses)
}

/// Resolves and binds color, material, lineweight, linetype, transparency, and
/// visibility across all bodies, occurrences, and PMI annotations after
/// `structure` and `notes` have finished populating CADIR.
pub(crate) fn bind_all_appearances(
    db: &DwgDatabase,
    display_only: &std::collections::BTreeSet<u64>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    map::bind_all_appearances(db, display_only, ir, losses);
}

/// Inserts a native record list into the `dwg` namespace arena when nonempty.
pub(crate) fn push_native_arena(
    token: NativeToken,
    ir: &mut CadIr,
    arena_name: &'static str,
    records: Vec<NativeRecord>,
) -> Result<(), CodecError> {
    if records.is_empty() {
        return Ok(());
    }
    ir.native
        .own_mut(token)
        .set_arena_records(arena_name, records)
        .map_err(|err| CodecError::Malformed(format!("dwg native arena {arena_name}: {err}")))
}
