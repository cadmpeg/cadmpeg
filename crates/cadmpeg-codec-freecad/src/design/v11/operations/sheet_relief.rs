// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal corner reliefs and flat patterns stated from the records their
//! properties stored.

use cadmpeg_ir::design::ops::sheet_metal::{
    CornerRelief, CornerReliefCentre, SheetMetal, SheetMetalKind,
};

use crate::design::corner_relief::{ReadCut, ReliefForm};
use crate::design::unfold::ReadFlat;

use super::bend_wall::k_factor_allowance;
use super::{Dimension, FeatureOperation, LossNote, NativeOption, NativeOptions, Stating};

pub(super) fn corner_relief(
    read: &ReadCut,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    for (name, what) in [
        ("Size", "expression of the relief size"),
        ("XOffset", "expression of the relief offset"),
        ("YOffset", "expression of the relief offset"),
    ] {
        if stating.is_driven(name) {
            dropped.push(what);
        }
    }
    let mut native_options = NativeOptions::from([(
        cadmpeg_ir::codec_name!("fcstd:Size"),
        NativeOption::Length(stating.dimension("Size", read.size.into(), read.size.get())),
    )]);
    let allowance = k_factor_allowance(
        stating,
        "kfactor",
        cadmpeg_ir::codec_name!("fcstd:kfactor"),
        read.k_factor,
        &mut native_options,
        &mut dropped,
    );
    stating.note(&dropped, losses);
    let measure = Some(Dimension::Literal(read.measure));
    let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
        allowance,
        native_options,
        ..SheetMetal::new(SheetMetalKind::CornerRelief {
            corners: vec![read
                .edges
                .each_ref()
                .map(|edge| stating.ordered_selection(edge))],
            relief: match read.form {
                ReliefForm::Round => CornerRelief::Round { diameter: measure },
                ReliefForm::Square => CornerRelief::Square { width: measure },
            },
            centre: CornerReliefCentre::BendCentreLines,
        })
    }));
    (operation, false)
}

pub(super) fn flat_pattern(
    read: &ReadFlat,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    if read.sketches {
        dropped.push("sketch of the flat pattern");
    }
    let mut native_options = NativeOptions::new();
    let allowance = k_factor_allowance(
        stating,
        "KFactor",
        cadmpeg_ir::codec_name!("fcstd:KFactor"),
        read.k_factor,
        &mut native_options,
        &mut dropped,
    );
    stating.note(&dropped, losses);
    let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
        allowance,
        native_options,
        ..SheetMetal::new(SheetMetalKind::FlatPattern {
            fixed: Some(stating.ordered_selection(&read.face)),
        })
    }));
    (operation, false)
}
