// SPDX-License-Identifier: Apache-2.0
//! The base flange that starts a sheet (§6.6), typed as a `Wall`.
//!
//! The wall's profile is the sketch of the profile feature the flange
//! consumes, its thickness is the thickness of the sheet-metal rule of the
//! template the flange starts, and its side is the side the flag words of the
//! flange's tail state. A base flange that follows no template adds to an
//! existing sheet and stays native, as does one whose profile feature,
//! sketch, closed profile, rule or flag words are not established.

use std::collections::HashMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::sheet_metal::{NormalSide, SheetMetal, SheetMetalKind};

use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::report::loss::LossNote;

use super::sheet_metal::Inputs;
use super::swept::{self, Context};
use crate::loss::{SldprtLossCode, NAMED_INSTANCES_PER_NOTE};
use crate::resolved_features::base_flanges::{BaseFlange, Side};

/// What typing the base flanges states.
#[derive(Default)]
pub(super) struct BaseFlanges {
    /// The quantity of each parameter a wall binds.
    pub(super) bound: HashMap<ParameterId, Quantity>,
    /// The base flanges left native, with the reason.
    pub(super) unprojected: Vec<(FeatureId, &'static str)>,
    /// The typed walls whose first tail flag word is unread.
    pub(super) first_flag_unread: Vec<FeatureId>,
}

/// Type each native base flange of `features` that starts a sheet.
pub(super) fn project(
    features: &mut [Feature],
    context: &Context<'_>,
    inputs: &Inputs<'_>,
) -> BaseFlanges {
    let mut out = BaseFlanges::default();
    for flange in inputs.base_flanges {
        let Some(at) = features.iter().position(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(flange.feature.as_str())
        }) else {
            continue;
        };
        if !matches!(
            features[at].definition.operation,
            FeatureOperation::Native { .. }
        ) {
            continue;
        }
        match wall(features, at, context, flange, inputs) {
            Ok((kind, parameter)) => {
                let FeatureOperation::Native {
                    native_options,
                    source_settings,
                    ..
                } = &mut features[at].definition.operation
                else {
                    continue;
                };
                let native_options = std::mem::take(native_options);
                let source_settings = std::mem::take(source_settings);
                features[at].definition.operation =
                    FeatureOperation::SheetMetal(Box::new(SheetMetal {
                        kind,
                        native_options,
                        source_settings,
                    }));
                if let Some(parameter) = parameter {
                    out.bound.insert(parameter, Quantity::LENGTH);
                }
                if flange.first_flag_unread {
                    out.first_flag_unread.push(features[at].id.clone());
                }
            }
            Err(reason) => out.unprojected.push((features[at].id.clone(), reason)),
        }
    }
    out
}

/// The wall of the base flange at `at` in `features`, and the parameter that
/// holds its thickness.
fn wall(
    features: &[Feature],
    at: usize,
    context: &Context<'_>,
    flange: &BaseFlange,
    inputs: &Inputs<'_>,
) -> Result<(SheetMetalKind, Option<ParameterId>), &'static str> {
    let template = flange
        .template
        .as_deref()
        .ok_or("the flange follows no sheet-metal template, so it adds to an existing sheet")?;
    if inputs
        .overridden
        .iter()
        .any(|overridden| overridden == template)
    {
        return Err(
            "a body's sheet-metal feature states a thickness other than the template's (DR-1261)",
        );
    }
    let side = match flange
        .side
        .ok_or("the flange's flag words state no side of its thickness")?
    {
        Side::Forward => NormalSide::Along,
        Side::Reversed => NormalSide::Against,
    };
    let profile_native = flange
        .profile
        .as_deref()
        .ok_or("the flange's profile feature is not established")?;
    let profile_at = features
        .iter()
        .position(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(profile_native)
        })
        .ok_or("the flange's profile feature is no member of the timeline")?;
    context.name(&features[profile_at].id, &features[at].id);
    if profile_at >= at {
        return Err("the flange's profile feature follows it in the timeline");
    }
    let FeatureOperation::Sketch(sketch) = &features[profile_at].definition.operation else {
        return Err("the flange's profile feature states no sketch");
    };
    if !context.sketch_of.values().any(|stated| stated == sketch) {
        return Err("the flange's profile sketch is not stated");
    }
    let profile = swept::profile(sketch, context, true)?;
    if !matches!(&profile.differences, Ok(differences) if differences.is_empty()) {
        return Err("the flange's profile sketch does not close the stored profile loops");
    }
    let rule = inputs
        .rules
        .iter()
        .find(|rule| {
            rule.native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(template)
        })
        .ok_or("the flange's template states no rule")?;
    let thickness = rule
        .thickness
        .clone()
        .ok_or("the flange's rule states no thickness")?;
    let parameter = if let Dimension::Parameter(parameter) = &thickness {
        Some(parameter.clone())
    } else {
        None
    };
    Ok((
        SheetMetalKind::Wall {
            profile: profile.picks,
            thickness: Some(thickness),
            side: Some(side),
            rule: Some(rule.id.clone()),
        },
        parameter,
    ))
}

/// The note naming the base flanges that stay native, with why.
pub(super) fn note(unprojected: &[(FeatureId, &'static str)]) -> Option<LossNote> {
    if unprojected.is_empty() {
        return None;
    }
    let shown = unprojected
        .iter()
        .take(NAMED_INSTANCES_PER_NOTE)
        .map(|(feature, why)| format!("{} ({why})", feature.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    let more = match unprojected.len().checked_sub(NAMED_INSTANCES_PER_NOTE) {
        Some(rest) if rest > 0 => format!(", and {rest} more"),
        _ => String::new(),
    };
    Some(SldprtLossCode::DesignSheetWallUnread.note(format!(
        "{} sheet-metal base flanges stay native: {shown}{more}",
        unprojected.len()
    )))
}

/// The note naming the typed base flanges whose first tail flag word is
/// unread.
pub(super) fn first_flag_note(unread: &[FeatureId]) -> Option<LossNote> {
    if unread.is_empty() {
        return None;
    }
    let shown = unread
        .iter()
        .take(NAMED_INSTANCES_PER_NOTE)
        .map(FeatureId::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let more = match unread.len().checked_sub(NAMED_INSTANCES_PER_NOTE) {
        Some(rest) if rest > 0 => format!(", and {rest} more"),
        _ => String::new(),
    };
    Some(SldprtLossCode::DesignSheetWallFirstFlagUnread.note(format!(
        "{} sheet-metal base flanges are typed from their side word alone; the first tail flag \
         word is unread (EV-23): {shown}{more}",
        unread.len()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_names_each_flange_and_its_reason() {
        let first = FeatureId::mint("sldprt:model:feature#first").unwrap();
        assert!(note(&[]).is_none());
        let text = note(&[(first, "no template")]).unwrap().message;
        assert!(text.contains("1 sheet-metal base flanges"));
        assert!(text.contains("first (no template)"));
    }

    #[test]
    fn the_first_flag_note_names_each_flange() {
        let first = FeatureId::mint("sldprt:model:feature#first").unwrap();
        assert!(first_flag_note(&[]).is_none());
        let text = first_flag_note(&[first]).unwrap().message;
        assert!(text.contains("1 sheet-metal base flanges"));
        assert!(text.contains("first tail flag word is unread (EV-23)"));
        assert!(text.contains("first"));
    }
}
