// SPDX-License-Identifier: Apache-2.0
//! Views, sheets, viewports, schedules, datums, linework, annotations, and
//! imported/linked drawing records for Autodesk Revit (`.rvt`, `.rfa`).
//!
//! Everything here is drawn rather than built: 3D views map to CADIR
//! [`cadmpeg_ir::views::SavedView`] and [`cadmpeg_ir::drawings::Drawing`];
//! plans, sections, elevations, drafting views, legends, schedules, and sheets
//! map to [`cadmpeg_ir::drawings::Drawing`]; dimensions, tags, texts, model
//! texts, and grid labels map to [`cadmpeg_ir::pmi::PmiAnnotation`] (never
//! building solids); imports, links, images, PDFs, point clouds, and decals
//! map to external/embedded [`cadmpeg_ir::assets::Asset`] records or explicit
//! losses.

mod emit;
mod helpers;
mod records;
mod schedules;
mod settings_classes;
mod types;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use std::collections::BTreeMap;

use crate::geometry::ElementGeometry;
use crate::model::{ElementSummary, RvtModel};
use crate::reader::ObjectGraph;
use crate::structure::PlacementData;

pub(crate) use settings_classes::is_settings_only_class;
pub(crate) use types::ViewsData;

/// Handler signature for one registered Revit element class.
pub(crate) type ViewClassHandler = fn(&ElementSummary, &ObjectGraph, &mut ViewsData);

/// Returns the `(class_name, handler)` pairs owned by the `views` module.
pub(crate) fn dispatch_entries() -> &'static [(&'static str, ViewClassHandler)] {
    records::ENTRIES
}

/// Inputs borrowed by [`emit`] when projecting views into CADIR.
pub(crate) struct ViewEmitInputs<'a> {
    pub(crate) model: &'a RvtModel,
    pub(crate) views: &'a ViewsData,
    pub(crate) placement: &'a PlacementData,
    pub(crate) elem_geoms: &'a BTreeMap<u64, ElementGeometry>,
}

/// Emits CADIR drawings, saved views, PMI annotations, assets, and truthful
/// losses for all views-module records collected in `inputs.views`.
pub(crate) fn emit(
    ctx: &DecodeContext<'_>,
    inputs: &ViewEmitInputs<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    emit::emit_all(ctx, inputs, attributes, ir, losses)
}

#[cfg(test)]
mod tests;
