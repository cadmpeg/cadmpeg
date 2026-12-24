// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal corner reliefs and flat patterns stated from the records their
//! properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, CornerRelief, SheetMetal, SheetMetalKind,
};

use crate::design::corner_relief::{ReadCut, ReliefForm};
use crate::design::unfold::ReadFlat;

use super::{Dimension, FeatureOperation, LossNote, NativeOption, NativeOptions, Stating};

/// The corner relief of `read`, and whether a stored operand is not in it.
pub(super) fn corner_relief(
    read: &ReadCut,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    if stating.is_driven("Size") {
        stating.note(&["expression of the relief size"], losses);
    }
    let measure = Some(Dimension::Literal(read.measure));
    let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind: SheetMetalKind::CornerRelief {
            corners: vec![read
                .edges
                .each_ref()
                .map(|edge| stating.ordered_selection(edge))],
            relief: match read.form {
                ReliefForm::Round => CornerRelief::Round { diameter: measure },
                ReliefForm::Square => CornerRelief::Square { width: measure },
            },
        },
        allowance: Some(BendAllowance::KFactor(stating.dimension(
            "kfactor",
            read.k_factor,
            read.k_factor.get(),
        ))),
        native_options: NativeOptions::from([(
            cadmpeg_ir::codec_name!("fcstd:Size"),
            NativeOption::Length(stating.dimension("Size", read.size.into(), read.size.get())),
        )]),
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}

/// The flat pattern of `read`, and whether a stored operand is not in it.
pub(super) fn flat_pattern(
    read: &ReadFlat,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    if read.sketches {
        stating.note(&["sketch of the flat pattern"], losses);
    }
    let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind: SheetMetalKind::FlatPattern {
            fixed: Some(stating.ordered_selection(&read.face)),
        },
        allowance: Some(BendAllowance::KFactor(stating.dimension(
            "KFactor",
            read.k_factor,
            read.k_factor.get(),
        ))),
        native_options: NativeOptions::new(),
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}
