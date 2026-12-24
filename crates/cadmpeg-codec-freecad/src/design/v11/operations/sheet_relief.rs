// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal corner reliefs and flat patterns stated from the records their
//! properties stored.

use std::collections::BTreeMap;

use cadmpeg_ir::design::ops::sheet_metal::{
    CornerRelief, CornerReliefCentre, SheetMetal, SheetMetalKind,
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
    let mut dropped = vec!["K-factor"];
    if stating.is_driven("Size") {
        dropped.push("expression of the relief size");
    }
    stating.note(&dropped, losses);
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
            centre: CornerReliefCentre::BendCentreLines,
        },
        native_options: NativeOptions::from([
            (
                cadmpeg_ir::codec_name!("fcstd:kfactor"),
                NativeOption::Real(stating.dimension(
                    "kfactor",
                    read.k_factor,
                    read.k_factor.get(),
                )),
            ),
            (
                cadmpeg_ir::codec_name!("fcstd:Size"),
                NativeOption::Length(stating.dimension("Size", read.size.into(), read.size.get())),
            ),
        ]),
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
    let mut dropped = vec!["K-factor"];
    if read.sketches {
        dropped.push("sketch of the flat pattern");
    }
    stating.note(&dropped, losses);
    let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind: SheetMetalKind::FlatPattern {
            fixed: Some(stating.ordered_selection(&read.face)),
        },
        native_options: NativeOptions::from([(
            cadmpeg_ir::codec_name!("fcstd:KFactor"),
            NativeOption::Real(stating.dimension("KFactor", read.k_factor, read.k_factor.get())),
        )]),
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}
