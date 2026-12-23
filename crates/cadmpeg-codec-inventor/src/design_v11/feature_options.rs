// SPDX-License-Identifier: Apache-2.0
//! Resolved source facts whose typed v11 operation cannot state them.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::design::{PmDcUnitDimension, ReadParameter};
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
        let target = feature.and_then(|feature| options_mut(&mut feature.definition.operation));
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

/// Options on the operations that can retain Inventor source controls.
pub(super) fn options_mut(operation: &mut FeatureOperation) -> Option<&mut NativeOptions> {
    match operation {
        FeatureOperation::Unresolved { native_options, .. }
        | FeatureOperation::Native { native_options, .. }
        | FeatureOperation::Stored { native_options, .. } => Some(native_options),
        FeatureOperation::Extrude(value) => Some(&mut value.native_options),
        FeatureOperation::Sweep(value) => Some(&mut value.native_options),
        FeatureOperation::Loft(value) => Some(&mut value.native_options),
        FeatureOperation::Fillet(value) => Some(&mut value.native_options),
        FeatureOperation::Chamfer(value) => Some(&mut value.native_options),
        FeatureOperation::Thicken(value) => Some(&mut value.native_options),
        FeatureOperation::Offset(value) => Some(&mut value.native_options),
        FeatureOperation::Hole(value) => Some(&mut value.native_options),
        FeatureOperation::Thread(value) => Some(&mut value.native_options),
        FeatureOperation::Split(value) => Some(&mut value.native_options),
        FeatureOperation::TransformBodies(value) => Some(&mut value.native_options),
        FeatureOperation::MoveFaces(value) => Some(&mut value.native_options),
        FeatureOperation::Knit(value) => Some(&mut value.native_options),
        FeatureOperation::SheetMetal(value) => Some(&mut value.native_options),
        _ => None,
    }
}

/// The native option that states a parameter, by the dimension of its unit.
pub(super) fn parameter_option(read: &ReadParameter) -> NativeOption {
    match read.dimension {
        PmDcUnitDimension::Length => NativeOption::Length(Dimension::Parameter(read.id.clone())),
        PmDcUnitDimension::Angle => NativeOption::Angle(Dimension::Parameter(read.id.clone())),
        PmDcUnitDimension::Dimensionless => {
            NativeOption::Real(Dimension::Parameter(read.id.clone()))
        }
    }
}
