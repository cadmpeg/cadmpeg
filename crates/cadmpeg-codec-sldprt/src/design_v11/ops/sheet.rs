// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal steps: bends, unfolds and folds.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::options::NativeOptions;

use super::Reader;
use crate::classification::{classify, FeatureClass};

/// The sheet-metal step of the reader's record, by its feature class.
pub(super) fn read(mut reader: Reader<'_>) -> FeatureOperation {
    let kind = match classify(reader.record) {
        Some(FeatureClass::SheetMetalUnfold) => {
            reader.unread("the fixed face and the bends of an unfold");
            SheetMetalKind::Unfold {
                fixed: None,
                bends: None,
            }
        }
        Some(FeatureClass::SheetMetalFold) => {
            reader.unread("the bends of a fold");
            SheetMetalKind::Refold { bends: None }
        }
        _ => {
            reader.unread("the angle, radius and side of a bend");
            SheetMetalKind::Bend {
                line: reader.unread_picks("the line of a bend"),
                angle: None,
                radius: None,
                radius_side: None,
                flat_length: None,
                zone: None,
                line_face: None,
                fixed_side: None,
            }
        }
    };
    FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}
