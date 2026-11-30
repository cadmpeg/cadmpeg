// SPDX-License-Identifier: Apache-2.0
//! The operation of a feature, stated from its record.

mod body;
mod datum;
mod dressup;
mod hole;
mod pattern;
mod sketch;
mod swept;

use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};

use super::read::Read;
use crate::records::Feature;

/// The operation of `family` that `record` states, `None` where the family's
/// projection states it from the v10 records.
pub(super) fn read(
    family: OperationFamily,
    record: &Feature,
    read: &Read<'_>,
) -> Option<FeatureOperation> {
    match family {
        OperationFamily::Combine
        | OperationFamily::DeleteBodies
        | OperationFamily::DeleteFaces
        | OperationFamily::Extend
        | OperationFamily::Flex
        | OperationFamily::ImplicitSweep
        | OperationFamily::Knit
        | OperationFamily::MoveFaces
        | OperationFamily::Offset
        | OperationFamily::Patch
        | OperationFamily::ReplaceFaces
        | OperationFamily::Split
        | OperationFamily::Thicken
        | OperationFamily::TransformBodies => body::read(record, read),
        OperationFamily::Datum => datum::read(record, read),
        OperationFamily::Chamfer
        | OperationFamily::Dome
        | OperationFamily::Draft
        | OperationFamily::Emboss
        | OperationFamily::Fillet
        | OperationFamily::Shell => dressup::read(record, read),
        OperationFamily::Hole | OperationFamily::Thread => hole::read(record, read),
        OperationFamily::Pattern => pattern::read(record, read),
        OperationFamily::Sketch | OperationFamily::SpatialSketch => sketch::read(record, read),
        OperationFamily::Curve
        | OperationFamily::Extrude
        | OperationFamily::Loft
        | OperationFamily::Revolve
        | OperationFamily::Rib
        | OperationFamily::Sweep => swept::read(record, read),
        _ => None,
    }
}
