// SPDX-License-Identifier: Apache-2.0
//! The sheet-metal Corner Relief (`moCornerRelief_c`), typed as a
//! `CornerRelief` (§6.6).
//!
//! The shape and the size of the cut are the stored ones. The corner is the
//! two bends the object names, each a native pick within the bend's feature.
//! A relief whose cut is not read stays native.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sheet_metal::{CornerCut, SheetMetalKind};
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeOwner, PickTarget, Picks, SetSelection,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;

use super::sheet_metal::{native_position, note, one_rule, position, typed, MM_PER_M};
use super::sketch::pick;
use crate::loss::SldprtLossCode;
use crate::resolved_features::corner_reliefs::{CornerRelief, Cut};

/// Type each native corner relief of `features` whose cut the object stream
/// states.
pub(super) fn project(features: &mut [Feature], reliefs: &[CornerRelief]) -> Vec<LossNote> {
    let mut native = Vec::new();
    let mut unstated = Vec::new();
    for relief in reliefs {
        let Some(at) = native_position(features, &relief.feature) else {
            continue;
        };
        let id = features[at].id.clone();
        let Some(cut) = relief.cut.and_then(cut) else {
            native.push((id, "its one cut is not read"));
            continue;
        };
        let bends = relief.bends.as_ref().and_then(|[first, second]| {
            Some([bend(features, at, first)?, bend(features, at, second)?])
        });
        unstated.push((
            id,
            match bends {
                Some(_) => "values beside the size of its cut",
                None => "the two bends at its corner, values beside the size of its cut",
            },
        ));
        let kind = SheetMetalKind::CornerRelief {
            corners: vec![bends.unwrap_or_else(|| [unread_bend(), unread_bend()])],
            cut,
            rule: one_rule(&features[..at]),
        };
        typed(&mut features[at], kind);
    }
    let code = SldprtLossCode::DesignSheetCornerReliefUnread;
    [
        note(code, "corner reliefs stay native", &native),
        note(
            code,
            "corner reliefs do not state all their operands",
            &unstated,
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The cut `stated` in metres, in millimetres.
fn cut(stated: Cut) -> Option<CornerCut> {
    let size = |metres: f64| PositiveLength::new(metres * MM_PER_M).map(Dimension::Literal);
    Some(match stated {
        Cut::Round(radius) => CornerCut::Round {
            radius: Some(size(radius)?),
        },
        Cut::Square(width) => CornerCut::Square {
            width: Some(size(width)?),
        },
        Cut::Tear => CornerCut::Tear,
    })
}

/// The pick of the bend that the history record `bend` makes before the
/// feature at `at`.
fn bend(features: &[Feature], at: usize, bend: &str) -> Option<SetSelection> {
    let maker = &features[..at][position(&features[..at], bend)?];
    let mut picked = pick(PickTarget::Native {
        within: Some(NativeOwner::Feature(maker.id.clone())),
    });
    picked.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Text(NonBlankString::new(bend.to_owned())?),
    });
    Some(SetSelection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(vec![picked]).ok()?),
        native: None,
    })
}

fn unread_bend() -> SetSelection {
    SetSelection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    }
}

#[cfg(test)]
mod tests;
