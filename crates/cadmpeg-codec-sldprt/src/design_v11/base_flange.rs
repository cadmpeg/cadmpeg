// SPDX-License-Identifier: Apache-2.0
//! The base flange that starts a sheet (§6.6), typed as a `Wall`.
//!
//! The wall's profile is the sketch of the profile feature the flange
//! consumes, its thickness is the thickness of the sheet-metal rule of the
//! template the flange starts, and its side is the side the flag words of the
//! flange's tail state. A base flange that follows no template adds to an
//! existing sheet, and takes the one rule of the design. A base flange whose
//! profile feature, sketch, closed profile, rule or flag words are not
//! established stays native.

use std::collections::HashMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::sheet_metal::{NormalSide, SheetMetalKind, SheetMetalRule};

use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::report::loss::LossNote;

use super::profile_check::{Difference, Unchecked};
use super::sheet_metal::Inputs;
use super::sheet_metal::{native_position, restate_native};
use super::swept::{self, Context};
use super::typed::counted_note;
use crate::loss::SldprtLossCode;
use crate::resolved_features::base_flanges::{BaseFlange, Side};
use crate::sole::sole;

#[derive(Default)]
pub(super) struct BaseFlanges {
    pub(super) bound: HashMap<ParameterId, Quantity>,
    pub(super) unprojected: Vec<(FeatureId, &'static str)>,
    pub(super) first_flag_unread: Vec<FeatureId>,
    pub(super) attached: Vec<FeatureId>,
    pub(super) unchecked: Vec<(FeatureId, Option<String>, Unchecked)>,
}

pub(super) fn project(
    features: &mut [Feature],
    context: &Context<'_>,
    inputs: &Inputs<'_>,
) -> BaseFlanges {
    let mut out = BaseFlanges::default();
    for flange in inputs.base_flanges {
        let Some(at) = native_position(features, &flange.feature) else {
            continue;
        };
        match wall(features, at, context, flange, inputs) {
            Ok(wall) => {
                if !restate_native(&mut features[at].definition.operation, wall.kind) {
                    continue;
                }
                if let Some(parameter) = wall.parameter {
                    out.bound.insert(parameter, Quantity::LENGTH);
                }
                if let Some(why) = wall.unchecked {
                    let (id, name) = (features[at].id.clone(), features[at].name.clone());
                    out.unchecked.push((id, name, why));
                }
                if flange.attached {
                    out.attached.push(features[at].id.clone());
                }
                if flange.flag_unread {
                    out.first_flag_unread.push(features[at].id.clone());
                }
            }
            Err(reason) => out.unprojected.push((features[at].id.clone(), reason)),
        }
    }
    out
}

/// A typed base flange, with the parameter of its thickness and the reason why its profile is not
/// compared to the stored profile loops.
struct Wall {
    kind: SheetMetalKind,
    parameter: Option<ParameterId>,
    unchecked: Option<Unchecked>,
}

fn wall(
    features: &[Feature],
    at: usize,
    context: &Context<'_>,
    flange: &BaseFlange,
    inputs: &Inputs<'_>,
) -> Result<Wall, &'static str> {
    let rule = match flange.template.as_deref() {
        Some(template) => inputs
            .rules
            .iter()
            .find(|rule| record_of(rule) == Some(template))
            .ok_or("the flange's template states no rule")?,
        None if flange.attached => sole(inputs.rules)
            .ok_or("the flange adds to an existing sheet, and the design has not one rule")?,
        None => return Err("the flange's sheet-metal template is not established"),
    };
    let overridden = inputs
        .overridden
        .iter()
        .find(|overridden| record_of(rule) == Some(overridden.template.as_str()));
    let own_thickness = match overridden {
        Some(overridden) => Some(overridden.thickness.clone().ok_or(
            "a body's sheet-metal feature states a thickness other than the template's (DR-1261)",
        )?),
        None => None,
    };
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
    let profile = swept::profile(sketch, None, context, true)?;
    let unchecked = comparison(&profile.differences)?;
    let thickness = own_thickness
        .map(Dimension::Parameter)
        .or_else(|| rule.thickness.clone())
        .ok_or("the flange's rule states no thickness")?;
    let parameter = if let Dimension::Parameter(parameter) = &thickness {
        Some(parameter.clone())
    } else {
        None
    };
    Ok(Wall {
        kind: SheetMetalKind::Wall {
            profile: profile.picks,
            thickness: Some(thickness),
            side: Some(side),
            rule: Some(rule.id.clone()),
        },
        parameter,
        unchecked,
    })
}

/// The reason why the sketch of a flange is not compared to the stored profile loops; `None` where
/// the two agree.
fn comparison(
    differences: &Result<Vec<Difference>, Unchecked>,
) -> Result<Option<Unchecked>, &'static str> {
    match differences {
        Ok(differences) if differences.is_empty() => Ok(None),
        Ok(_) => Err("the flange's profile sketch does not close the stored profile loops"),
        Err(Unchecked::NoProfileCurve | Unchecked::NoStoredLoop) => {
            Err("the flange's profile sketch or its stored profile holds no curve")
        }
        Err(why) => Ok(Some(*why)),
    }
}

fn record_of(rule: &SheetMetalRule) -> Option<&str> {
    rule.native_ref
        .as_ref()
        .map(cadmpeg_ir::ids::Identity::as_str)
}

pub(super) fn attached_note(attached: &[FeatureId]) -> Option<LossNote> {
    counted_note(
        SldprtLossCode::DesignSheetWallAttachmentAssumed,
        attached,
        format_args!(
            "sheet-metal base flanges after the first are taken as walls of the existing sheet, \
             with its rule"
        ),
        |feature| feature.as_str().to_owned(),
    )
}

pub(super) fn first_flag_note(unread: &[FeatureId]) -> Option<LossNote> {
    counted_note(
        SldprtLossCode::DesignSheetWallFirstFlagUnread,
        unread,
        format_args!(
            "sheet-metal base flanges are typed from their side word alone; a tail flag \
             is unread (EV-23)"
        ),
        |feature| feature.as_str().to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::{comparison, Difference, Unchecked};

    #[test]
    fn a_wall_needs_a_stored_profile_that_does_not_differ_from_its_sketch() {
        assert_eq!(comparison(&Ok(Vec::new())), Ok(None));
        assert!(comparison(&Ok(vec![Difference::Extra])).is_err());
        assert!(comparison(&Err(Unchecked::NoProfileCurve)).is_err());
        assert!(comparison(&Err(Unchecked::NoStoredLoop)).is_err());
        for why in [Unchecked::CurveKind, Unchecked::Unplaced] {
            assert_eq!(comparison(&Err(why)), Ok(Some(why)));
        }
    }
}
