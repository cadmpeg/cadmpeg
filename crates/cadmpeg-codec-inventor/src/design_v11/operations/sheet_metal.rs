// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal operations with complete v11 operands.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{BendSet, NormalSide, SheetMetal, SheetMetalKind};
use cadmpeg_ir::features::sheet_metal_forms::SheetMetalThicknessSide;
use cadmpeg_ir::features::FeatureOperation as LegacyOperation;

use super::selections::SketchData;
use super::{selections, Projected};

pub(super) fn operation(
    value: &LegacyOperation,
    sketches: SketchData<'_>,
) -> Option<Projected<FeatureOperation>> {
    let kind = match value {
        LegacyOperation::SheetMetalBaseFlange { profile, thickness, side } => (|| {
            Ok(SheetMetalKind::Wall {
                profile: selections::take_planar(profile, sketches)?,
                thickness: thickness.map(Dimension::Literal),
                side: side.map(|side| match side {
                    SheetMetalThicknessSide::Forward => NormalSide::Along,
                    SheetMetalThicknessSide::Reverse => NormalSide::Against,
                    SheetMetalThicknessSide::Symmetric => NormalSide::Symmetric,
                }),
                rule: None,
            })
        })(),
        LegacyOperation::SheetMetalUnfold { construction } if construction.neutral_factor.is_none() => (|| {
            let bends = match (construction.all_bends, &construction.bends) {
                (Some(true), None) => Some(BendSet::All),
                (Some(false) | None, Some(faces)) => Some(BendSet::Selected(selections::face(faces)?)),
                (None, None) => None,
                _ => return Err("the unfold has conflicting bend selection controls"),
            };
            Ok(SheetMetalKind::Unfold {
                fixed: construction.stationary.as_ref().map(selections::face).transpose()?,
                bends,
            })
        })(),
        LegacyOperation::SheetMetalAttachedPlate { .. } => Err("the attached plate has an attachment edge outside the v11 wall contract"),
        LegacyOperation::SheetMetalBend { .. } => Err("the attached bend stores plate, relief, and transition operands outside the v11 bend contract"),
        LegacyOperation::SheetMetalUnfold { .. } => Err("the unfold stores a feature-local neutral factor outside the v11 unfold contract"),
        LegacyOperation::SheetMetalRefold { construction } if construction.unfold.is_none() => Ok(SheetMetalKind::Refold { bends: None }),
        LegacyOperation::SheetMetalRefold { .. } => Err("the refold selects an unfold feature outside the v11 bend-set contract"),
        LegacyOperation::SheetMetalCorner { .. } => Err("the unchanged corner effect has no v11 corner-break operation"),
        _ => return None,
    };
    Some(kind.map(|kind| {
        FeatureOperation::SheetMetal(Box::new(SheetMetal {
            kind,
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        }))
    }))
}
