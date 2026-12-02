// SPDX-License-Identifier: Apache-2.0
//! Resolved source facts whose typed v11 operation cannot state them.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::loss::InventorLossCode;

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    options: &BTreeMap<FeatureId, NativeOptions>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for (id, facts) in options {
        let feature = ir
            .design
            .features
            .binary_search_by(|feature| feature.id.cmp(id))
            .ok()
            .map(|index| &mut ir.design.features[index]);
        let target = feature.and_then(|feature| match &mut feature.definition.operation {
            FeatureOperation::Unresolved { native_options, .. }
            | FeatureOperation::Native { native_options, .. }
            | FeatureOperation::Stored { native_options, .. } => Some(native_options),
            FeatureOperation::SheetMetal(sheet) => Some(&mut sheet.native_options),
            _ => None,
        });
        if let Some(target) = target {
            ctx.charge_entities(
                cadmpeg_core::decode::u64_from_index(facts.len()),
                "state Inventor feature options",
            )?;
            target.extend(facts.clone());
        } else {
            let names = facts
                .keys()
                .map(cadmpeg_ir::design::names::CodecName::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(InventorLossCode::FeatureDesignOperationNative.note(format!(
                "Feature {id} has resolved source facts {names} that its design operation cannot state."
            )));
        }
    }
    Ok(())
}
