// SPDX-License-Identifier: Apache-2.0
//! Embosses in the v11 design layer (§6.4).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{Emboss, EmbossEffect};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, Targets};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::design::units::{Quantity, ValueKind};

use super::body::Source;
use crate::records::feature::emboss::DesignEmbossConstruction;
use crate::records::topology::construction::DesignConstructionOperandGroup;

/// The group of the scope at `record`.
fn group<'a>(
    record: Option<u32>,
    source: &Source<'a>,
) -> Option<&'a DesignConstructionOperandGroup> {
    source
        .read
        .groups(source.scope)
        .iter()
        .copied()
        .find(|group| Some(group.record_index) == record)
}

/// An emboss. The sign of its depth states whether it raises or sinks its
/// profile.
pub(super) fn emboss(
    stored: Option<&DesignEmbossConstruction>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let profile = group(stored.map(|stored| stored.profile_group.value), source)
        .and_then(|group| {
            let sketch = stored.and_then(|stored| stored.sketch_profile.as_ref());
            source.read.profile(source.scope, group, sketch)
        })
        .unwrap_or_else(|| source.unread("the profile"));
    let face = group(stored.map(|stored| stored.face_group.value), source);
    let face = source.members(face, "the embossed face");
    let depth = source.role("Depth", &ValueKind::Quantity(Quantity::LENGTH));
    let sign = depth.and_then(|depth| match &depth.value {
        Some(ParameterValue::Number(value)) => value.get().partial_cmp(&0.0),
        _ => None,
    });
    let effect = match depth.zip(sign) {
        Some((depth, std::cmp::Ordering::Greater)) => EmbossEffect::Emboss {
            depth: Some(Dimension::Parameter(depth.id.clone())),
        },
        Some((depth, std::cmp::Ordering::Less)) => EmbossEffect::Engrave {
            depth: Some(Dimension::Negated(depth.id.clone())),
        },
        Some((_, std::cmp::Ordering::Equal)) | None => {
            EmbossEffect::Native(cadmpeg_core::nonblank_literal!("f3d:wrap_unresolved"))
        }
    };
    let distance = |role: &str| {
        source
            .role(role, &ValueKind::Quantity(Quantity::LENGTH))
            .map(|parameter| NativeOption::Length(Dimension::Parameter(parameter.id.clone())))
    };
    let unsigned = matches!(effect, EmbossEffect::Native(_));
    let rotation = source
        .role("Rotation Angle", &ValueKind::Quantity(Quantity::ANGLE))
        .map(|parameter| NativeOption::Angle(Dimension::Parameter(parameter.id.clone())));
    let native_options = [
        (
            cadmpeg_ir::codec_name!("f3d:wrap_depth"),
            distance("Depth").filter(|_| unsigned),
        ),
        (
            cadmpeg_ir::codec_name!("f3d:emboss_horizontal_distance"),
            distance("Horizontal Distance"),
        ),
        (
            cadmpeg_ir::codec_name!("f3d:emboss_vertical_distance"),
            distance("Vertical Distance"),
        ),
        (cadmpeg_ir::codec_name!("f3d:emboss_rotation"), rotation),
    ]
    .into_iter()
    .filter_map(|(name, value)| Some((name, value?)))
    .collect();
    source.unstated("the mapping");
    FeatureOperation::Emboss(Box::new(Emboss {
        profile,
        effect,
        face: Some(face),
        mapping: None,
        direction: None,
        targets: Some(Targets::unread(Anchor::Input)),
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

#[cfg(test)]
mod tests;
