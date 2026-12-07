// SPDX-License-Identifier: Apache-2.0
//! A `Rib` or `Web` wall in the v11 design layer (f3d.md §3.1).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::swept::{Rib, RibGrowth};
use cadmpeg_ir::design::options::{
    Boolean, BooleanOp, NativeOption, NativeOptions, Targets, Thickness,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};

use super::body::{Source, MM_PER_CM};
use crate::loss::F3dLossCode;
use crate::records::feature::rib::DesignRibOperation;

/// The wall of a `Rib`, which grows in the sketch plane of its curves, or of a
/// `Web`, which grows normal to that plane.
pub(super) fn rib(
    stored: &DesignRibOperation,
    growth: RibGrowth,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let profile = source.listed(
        stored.profile_groups.iter().map(|group| group.value),
        "the curves of the wall",
    );
    let value = source.scalar(stored.thickness_owner.value, Quantity::LENGTH, positive);
    if value.is_none() {
        source.unstated("the thickness");
    }
    let thickness = if stored.symmetric.value {
        value.map(Thickness::Symmetric)
    } else {
        source.unstated("the side of the wall");
        Some(Thickness::OneSide { value, side: None })
    };
    let extent = match stored.depth_owner {
        None => Some(Limit::Next),
        Some(owner) => {
            let depth = source.scalar(owner.value, Quantity::LENGTH, |cm| {
                Length::new(cm * MM_PER_CM)
            });
            if depth.is_none() {
                source.unstated("the depth");
            }
            depth.map(Limit::Amount)
        }
    };
    let native_options = wall_finish(stored, source);
    let targets = source.listed([stored.body_group.value], "the body that the wall joins");
    FeatureOperation::Rib(Box::new(Rib {
        profile,
        thickness,
        growth: Some(growth),
        flipped: Some(Dimension::Literal(stored.flipped.value)),
        extent,
        draft: None,
        thickness_at: None,
        root_fillet: None,
        extend_profile: stored
            .extended
            .map(|extended| Dimension::Literal(extended.value)),
        boolean: Some(Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(Targets::Selected(targets)),
        }),
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// The draft angle and the root fillet radius, which the native options keep.
fn wall_finish(stored: &DesignRibOperation, source: &mut Source<'_>) -> NativeOptions {
    let mut options = NativeOptions::new();
    if let Some(draft) = source.scalar(stored.draft_owner.value, Quantity::ANGLE, Angle::new) {
        options.insert(
            cadmpeg_ir::codec_name!("f3d:draft_angle"),
            NativeOption::Angle(draft),
        );
    }
    if let Some(radius) = source.scalar(stored.fillet_owner.value, Quantity::LENGTH, |cm| {
        Length::new(cm * MM_PER_CM)
    }) {
        options.insert(
            cadmpeg_ir::codec_name!("f3d:root_fillet_radius"),
            NativeOption::Length(radius),
        );
    }
    source.assume(
        F3dLossCode::FeatureRibWallFinishNative,
        format_args!(
            "the draft angle and the root fillet radius that owner records {} and {} store stay in the native options (DR-1241)",
            stored.draft_owner.value, stored.fillet_owner.value
        ),
    );
    options
}

fn positive(cm: f64) -> Option<PositiveLength> {
    PositiveLength::new(cm * MM_PER_CM)
}

#[cfg(test)]
mod tests;
