// SPDX-License-Identifier: Apache-2.0
//! The gap, relief and corner values of a sheet-metal rule (§6.6).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SheetMetalRuleId;
use cadmpeg_ir::design::ops::sheet_metal::{Relief, ReliefShape};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length};

use super::{positive, MM_PER_CM};
use crate::loss::F3dLossCode;
use crate::records::sheet_metal_settings::DesignRuleReliefs;

/// The bend relief that `stored` states. The values that have no field in a
/// rule go to `options`, and the names of those that no length represents to
/// `retained`.
pub(super) fn project(
    stored: DesignRuleReliefs,
    options: &mut NativeOptions,
    retained: &mut Vec<&'static str>,
) -> Relief {
    for (key, value) in [
        (
            cadmpeg_ir::codec_name!("f3d:two_bend_relief_placement"),
            stored.two_bend_placement,
        ),
        (
            cadmpeg_ir::codec_name!("f3d:two_bend_relief_shape"),
            stored.two_bend_shape,
        ),
        (
            cadmpeg_ir::codec_name!("f3d:three_bend_relief_shape"),
            stored.three_bend_shape,
        ),
    ] {
        options.insert(
            key,
            NativeOption::Integer(Dimension::Literal(i64::from(value))),
        );
    }
    for (key, name, value) in [
        (cadmpeg_ir::codec_name!("f3d:gap"), "its gap", stored.gap),
        (
            cadmpeg_ir::codec_name!("f3d:bend_relief_remnant"),
            "its bend-relief remnant",
            stored.remnant,
        ),
        (
            cadmpeg_ir::codec_name!("f3d:two_bend_relief_size"),
            "its two-bend relief size",
            stored.two_bend_size,
        ),
        (
            cadmpeg_ir::codec_name!("f3d:three_bend_relief_radius"),
            "its three-bend relief radius",
            stored.three_bend_radius,
        ),
    ] {
        if let Some(length) = Length::new(value.get() * MM_PER_CM) {
            options.insert(key, NativeOption::Length(Dimension::Literal(length)));
        } else {
            retained.push(name);
        }
    }
    let mut neutral = |name, value: FiniteReal| {
        let length = positive(value.get()).map(Dimension::Literal);
        if length.is_none() {
            retained.push(name);
        }
        length
    };
    Relief {
        shape: NonBlankString::new(format!("f3d:bend_relief:{}", stored.shape))
            .map(ReliefShape::Native),
        width: neutral("its bend-relief width", stored.width),
        width_ratio: None,
        depth: neutral("its bend-relief depth", stored.depth),
    }
}

/// The loss of the values of rule `id` whose places are assumed.
pub(super) fn assumed(id: &SheetMetalRuleId, stored: DesignRuleReliefs) -> LossNote {
    let gap = if stored.gap_assumed { "the gap, " } else { "" };
    F3dLossCode::SheetMetalRuleReliefAssumed.note(format!(
        "The places of {gap}the bend-relief shape, the two-bend relief placement and shape, and the three-bend relief radius in sheet-metal rule {id} are assumed (DR-93)."
    ))
}
