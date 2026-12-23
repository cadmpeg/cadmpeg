// SPDX-License-Identifier: Apache-2.0
//! The parameters that drive the relief and transition of a bend.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
use cadmpeg_ir::design::options::NativeOption;

use crate::feature::sheet_metal::{operands, SheetMetalProperty};
use crate::feature::{PmDcFeature, PmDcFeatureProperty};
use crate::pmdc::PmDcReference;

/// Slots of the relief and transition records of a bend.
const RELIEF_SLOT: usize = 4;
const TRANSITION_SLOT: usize = 7;

/// Binds each relief and transition length that `operation` states to the
/// parameter that the relief or transition record of `record` names. A length
/// whose reference names no parameter keeps its value.
pub(super) fn bind<'a>(
    operation: &mut FeatureOperation,
    record: &PmDcFeature,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    parameter: impl Fn(PmDcReference) -> Option<ParameterId>,
) {
    let FeatureOperation::SheetMetal(sheet) = operation else {
        return;
    };
    let control =
        |slot: usize| operands::sheet(property(*record.properties.references().get(slot)?)?);
    let mut bound = Vec::new();
    if let Some(SheetMetalProperty::Relief {
        width,
        depth,
        minimum_remnant,
        seam_gap,
        ..
    }) = control(RELIEF_SLOT)
    {
        let [width, depth, minimum_remnant, seam_gap] =
            [*width, *depth, *minimum_remnant, *seam_gap].map(&parameter);
        if let SheetMetalKind::AttachedBend { relief, .. } = &mut sheet.kind {
            set(&mut relief.width, width.as_ref());
            set(&mut relief.depth, depth.as_ref());
            set(&mut relief.minimum_remnant, minimum_remnant.as_ref());
            set(&mut relief.seam_gap, seam_gap.as_ref());
        }
        bound.extend([
            (cadmpeg_ir::codec_name!("inventor:relief_width"), width),
            (cadmpeg_ir::codec_name!("inventor:relief_depth"), depth),
            (
                cadmpeg_ir::codec_name!("inventor:minimum_remnant"),
                minimum_remnant,
            ),
            (cadmpeg_ir::codec_name!("inventor:seam_gap"), seam_gap),
        ]);
    }
    if let Some(SheetMetalProperty::Transition { radius, .. }) = control(TRANSITION_SLOT) {
        let radius = parameter(*radius);
        if let SheetMetalKind::AttachedBend {
            transition_radius, ..
        } = &mut sheet.kind
        {
            set(transition_radius, radius.as_ref());
        }
        bound.push((
            cadmpeg_ir::codec_name!("inventor:transition_radius"),
            radius,
        ));
    }
    for (key, id) in bound {
        if let (Some(NativeOption::Length(length)), Some(id)) =
            (sheet.native_options.get_mut(&key), id)
        {
            *length = Dimension::Parameter(id);
        }
    }
}

fn set<T>(dimension: &mut Dimension<T>, parameter: Option<&ParameterId>) {
    if let Some(id) = parameter {
        *dimension = Dimension::Parameter(id.clone());
    }
}

#[cfg(test)]
mod tests;
