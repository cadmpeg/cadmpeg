// SPDX-License-Identifier: Apache-2.0
//! Fills.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::surface::{Patch, PatchBounds};
use cadmpeg_ir::design::options::{NativeOptions, SheetOutput};

use crate::decode::operation::Profile;

use super::{selections, Projected, Stated};

pub(super) fn fill(
    holder: &FeatureId,
    stated: &Stated<'_>,
    native_options: NativeOptions,
) -> Projected {
    Projected::whole(FeatureOperation::Patch(Box::new(Patch {
        bounds: PatchBounds::Profile(selections::profile(&Profile::Unread, holder, stated)),
        passing: None,
        planar: None,
        simplified: None,
        output: SheetOutput {
            solid: None,
            boolean: None,
        },
        native_options,
        source_settings: NativeOptions::new(),
    })))
}
