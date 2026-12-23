// SPDX-License-Identifier: Apache-2.0
//! The cut option of a sheet-metal cutout (`docs/formats/solidedge.md` §6.1).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::SheetCutNormal;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use super::{is, optional_double_slot, Cluster, Object, TypeTable};
use crate::layout::sheet_cutout_slots;
use crate::loss::SolidEdgeLossCode;

/// The option value of a cut whose walls are square to the sheet.
const OPTION_SQUARE: f64 = 181.0;

/// The native option that keeps an option value the cut does not state.
const OPTION_KEY: &str = "solidedge:sheet-cutout-option";

/// Whether a sheet-metal feature that is not suppressed comes before `id`.
/// The sheet-metal features are projected after the extents, so each one still
/// has its unresolved operation here.
fn follows_sheet_metal(ir: &CadIr, id: &FeatureId) -> bool {
    ir.design
        .features
        .iter()
        .take_while(|feature| feature.id != *id)
        .any(|feature| {
            feature.suppressed != Some(Dimension::Literal(true))
                && matches!(
                    feature.definition.operation,
                    FeatureOperation::SheetMetal(_)
                        | FeatureOperation::Unresolved {
                            family: OperationFamily::SheetMetal,
                            ..
                        }
                )
        })
}

/// State the cut option of the sheet-metal cutout `object` on `operation`, and
/// return the loss that names the assumed reading. `end` is the end of the
/// function name plus the shift of the profile run.
pub(super) fn state(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    ir: &CadIr,
    id: &FeatureId,
    operation: &mut FeatureOperation,
) -> Option<LossNote> {
    let FeatureOperation::Extrude(extrude) = operation else {
        return None;
    };
    let option = optional_double_slot(
        cluster,
        types,
        object,
        end,
        sheet_cutout_slots::CUT_OPTION,
        "cut option",
    );
    let along = "the cut is assumed to run along the profile normal";
    let reading = match option {
        Ok(Some(value)) if is(value, OPTION_SQUARE) && follows_sheet_metal(ir, id) => {
            extrude.sheet_cut = Some(SheetCutNormal::Both);
            "the cut option 181 is assumed to select walls that are square to both faces of the \
             sheet"
                .to_owned()
        }
        Ok(Some(value)) => {
            if let Some(value) = FiniteReal::new(value) {
                extrude.native_options.insert(
                    cadmpeg_ir::codec_name!(OPTION_KEY),
                    NativeOption::Real(Dimension::Literal(value)),
                );
            }
            if is(value, OPTION_SQUARE) {
                format!(
                    "no active sheet-metal feature comes before the cut, so {along}; the native \
                     option {OPTION_KEY} keeps the cut option 181"
                )
            } else {
                format!("the cut option {value} has no known meaning; {along}")
            }
        }
        Ok(None) => format!("the cut option names no object; {along}"),
        Err(reason) => format!("the cut option does not read ({reason}); {along}"),
    };
    Some(SolidEdgeLossCode::FeatureSheetCutoutAssumed.note(format!(
        "feature object {:#x}: a sheet-metal cutout is read with the profile and extent slots of \
         a cutout; {reading}",
        object.id
    )))
}

#[cfg(test)]
mod tests;
