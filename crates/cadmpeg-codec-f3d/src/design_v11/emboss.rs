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
use crate::loss::F3dLossCode;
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

fn parameter<'a>(
    stored: Option<&DesignEmbossConstruction>,
    role: &str,
    kind: &ValueKind,
    source: &Source<'a>,
) -> Option<&'a cadmpeg_ir::design::parameter::DesignParameter> {
    stored
        .and_then(|stored| {
            stored
                .scalar_owners()
                .into_iter()
                .find(|(_, name)| *name == role)
        })
        .and_then(|(record, _)| source.owner(record.value, kind))
        .or_else(|| source.role(role, kind))
}

/// The value of `role` is stated by role where owner record `record` does not
/// hold its parameter, and left out where the parameter has another quantity.
fn owner(record: u32, role: &'static str, source: &mut Source<'_>) {
    let quantity = match role {
        "Rotation Angle" => Quantity::ANGLE,
        _ => Quantity::LENGTH,
    };
    let kind = ValueKind::Quantity(quantity);
    match source.owner(record, &kind).or_else(|| source.role(role, &kind)) {
        Some(parameter) if !source.is_owned_by(parameter, record) => source.assume(
            F3dLossCode::EmbossScalarOwnerAssumed,
            format_args!(
                "the {role} parameter is read by its role, because owner record {record} does not hold it (DR-121)"
            ),
        ),
        Some(_) => {}
        None if source
            .own_parameters()
            .any(|parameter| super::pattern::has_role(parameter, role)) =>
        {
            source.unstated("a scalar with no unit of its role");
        }
        None => {}
    }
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
    let depth = parameter(
        stored,
        "Depth",
        &ValueKind::Quantity(Quantity::LENGTH),
        source,
    );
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
    match effect {
        EmbossEffect::Native(_) => source.unstated("the depth"),
        _ => source.assume(
            F3dLossCode::EmbossDepthSignAssumed,
            "a positive depth is read as raised material and a negative depth as sunk material (DR-121)",
        ),
    }
    for (record, role) in stored.map_or_else(Vec::new, |stored| stored.scalar_owners().to_vec()) {
        owner(record.value, role, source);
    }
    let distance = |role: &str| {
        parameter(stored, role, &ValueKind::Quantity(Quantity::LENGTH), source)
            .map(|parameter| NativeOption::Length(Dimension::Parameter(parameter.id.clone())))
    };
    let unsigned = matches!(effect, EmbossEffect::Native(_));
    let rotation = parameter(
        stored,
        "Rotation Angle",
        &ValueKind::Quantity(Quantity::ANGLE),
        source,
    )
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
    source.unread.push("the target bodies");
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
