// SPDX-License-Identifier: Apache-2.0
//! Embosses in the v11 design layer (§6.4).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{Emboss, EmbossEffect};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, Targets};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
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

/// The scalar roles of an emboss, in the order of their owner references.
const ROLES: [&str; 4] = [
    "Depth",
    "Horizontal Distance",
    "Vertical Distance",
    "Rotation Angle",
];

/// The owner record of `role`.
fn record(stored: Option<&DesignEmbossConstruction>, role: &str) -> Option<u32> {
    stored?
        .scalar_owners()
        .into_iter()
        .find(|(_, name)| *name == role)
        .map(|(record, _)| record.value)
}

/// The one parameter of `kind` with the stored role `role` that no owner
/// record of another role holds.
fn by_role<'a>(
    stored: Option<&DesignEmbossConstruction>,
    role: &str,
    kind: &ValueKind,
    source: &Source<'a>,
) -> Option<&'a DesignParameter> {
    let others = stored.map_or_else(Vec::new, |stored| {
        stored
            .scalar_owners()
            .into_iter()
            .filter(|(_, name)| *name != role)
            .map(|(record, _)| record.value)
            .collect()
    });
    let mut found = source.own_parameters().filter(|parameter| {
        parameter.kind.as_ref() == Some(kind)
            && super::pattern::has_role(parameter, role)
            && !others
                .iter()
                .any(|record| source.is_owned_by(parameter, *record))
    });
    let parameter = found.next()?;
    found.next().is_none().then_some(parameter)
}

fn parameter<'a>(
    stored: Option<&DesignEmbossConstruction>,
    role: &str,
    kind: &ValueKind,
    source: &Source<'a>,
) -> Option<&'a DesignParameter> {
    record(stored, role)
        .and_then(|record| source.owner(record, kind))
        .or_else(|| by_role(stored, role, kind, source))
}

/// The stored role of `parameter` where it is not `role`.
fn other_role<'a>(parameter: &'a DesignParameter, role: &str) -> Option<&'a str> {
    match parameter
        .source_settings
        .get(&cadmpeg_ir::codec_name!("f3d:role"))
    {
        Some(NativeOption::Text(Dimension::Literal(name))) if name.as_str() != role => {
            Some(name.as_str())
        }
        _ => None,
    }
}

/// Notes how the value of `role` is bound: by its owner record against a
/// conflicting role label, by role where the owner record holds no single
/// parameter of its quantity, or not at all.
fn check(stored: Option<&DesignEmbossConstruction>, role: &'static str, source: &mut Source<'_>) {
    let quantity = match role {
        "Rotation Angle" => Quantity::ANGLE,
        _ => Quantity::LENGTH,
    };
    let kind = ValueKind::Quantity(quantity);
    let record = record(stored, role);
    if let Some((record, parameter)) =
        record.and_then(|record| Some((record, source.owner(record, &kind)?)))
    {
        if let Some(label) = other_role(parameter, role) {
            source.assume(
                F3dLossCode::EmbossScalarOwnerAssumed,
                format_args!(
                    "the {role} parameter is read by owner record {record}, whose parameter has the role label {label} (DR-121)"
                ),
            );
        }
        return;
    }
    if by_role(stored, role, &kind, source).is_some() {
        if let Some(record) = record {
            source.assume(
                F3dLossCode::EmbossScalarOwnerAssumed,
                format_args!(
                    "the {role} parameter is read by its role, because owner record {record} does not hold exactly one parameter of its quantity (DR-121)"
                ),
            );
        }
        return;
    }
    let held = source.held(role);
    match held
        .iter()
        .filter(|parameter| parameter.kind.as_ref() == Some(&kind))
        .count()
    {
        0 if held.is_empty() => {}
        0 => source.unstated("a scalar with no unit of its role"),
        1 => source.unstated("a scalar whose parameter the owner record of another role holds"),
        _ => source.unstated("a scalar role that more than one parameter holds"),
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
    for role in ROLES {
        check(stored, role, source);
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
