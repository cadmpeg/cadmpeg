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
        native_options,
        ..Patch::new(
            PatchBounds::Profile(selections::profile(&Profile::Unread, holder, stated)),
            SheetOutput::new(),
        )
    })))
}

pub(super) fn wall(
    profile: &Profile,
    thickness: Option<cadmpeg_ir::scalar::NonZeroLength>,
    holder: &FeatureId,
    stated: &Stated<'_>,
    mut native_options: NativeOptions,
) -> Result<Projected, cadmpeg_core::CodecError> {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::sheet_metal::{SheetMetal, SheetMetalKind};
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::scalar::PositiveLength;
    if let Some(signed) = thickness.and_then(|value| cadmpeg_ir::scalar::Length::new(value.get())) {
        native_options.insert(
            super::options::key("signed_thickness")?,
            NativeOption::Length(Dimension::Literal(signed)),
        );
    }
    Ok(Projected {
        operation: FeatureOperation::SheetMetal(Box::new(SheetMetal {
            native_options,
            ..SheetMetal::new(SheetMetalKind::Wall {
                profile: selections::profile(profile, holder, stated),
                thickness: thickness
                    .and_then(|value| PositiveLength::new(value.get().abs()))
                    .map(Dimension::Literal),
                side: None,
                rule: None,
            })
        })),
        partial: true,
    })
}

pub(super) fn flange(
    angle: Option<cadmpeg_ir::scalar::Angle>,
    native_options: NativeOptions,
) -> Projected {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::sheet_metal::{BendSpec, Flange, SheetMetal, SheetMetalKind};
    Projected {
        operation: FeatureOperation::SheetMetal(Box::new(SheetMetal {
            native_options,
            ..SheetMetal::new(SheetMetalKind::Flange(Flange {
                angle: angle.map(Dimension::Literal),
                ..Flange::new(selections::unread(), BendSpec::new())
            }))
        })),
        partial: true,
    }
}
