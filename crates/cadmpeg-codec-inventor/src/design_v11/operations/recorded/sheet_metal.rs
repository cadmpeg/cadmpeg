// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal operations.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal as sheet;
use cadmpeg_ir::design::options::{Thickness, WallSide};
use cadmpeg_ir::features::geometry::FeatureDirection3;
use cadmpeg_ir::scalar::{Length, PositiveLength};
use cadmpeg_ir::units::UnitVector3;

use crate::feature::maps::ProfileRead;
use crate::feature::operation::operands::PlateSide;
use crate::feature::operation::{ContourSide, Operation};

use super::super::selections::SketchData;
use super::super::{selections, swept, Projected};

pub(super) const NEUTRAL: &str =
    "the contour flange has a feature-local neutral factor outside its v11 contract";

pub(super) fn kind(
    operation: &Operation,
    sketches: SketchData<'_>,
) -> Projected<sheet::SheetMetalKind> {
    Ok(match operation {
        Operation::Contour { .. } => contour(operation, sketches)?,
        // The wall of an attached plate leaves out the edges it attaches to.
        Operation::Wall {
            profile,
            thickness,
            side,
        }
        | Operation::AttachedPlate {
            profile,
            thickness,
            side,
            ..
        } => sheet::SheetMetalKind::Wall {
            profile: selections::state_profile(Some(profile), sketches)?,
            thickness: Some(Dimension::Literal(*thickness)),
            side: Some(match side {
                PlateSide::Forward => sheet::NormalSide::Along,
                PlateSide::Reverse => sheet::NormalSide::Against,
            }),
            rule: None,
        },
        Operation::Bend(_) => {
            return Err(
                "the attached bend stores plate, relief, and transition operands outside the v11 bend contract",
            )
        }
        Operation::Corner { .. } => {
            return Err("the unchanged corner effect has no v11 corner-break operation")
        }
        Operation::Unfold { stationary, bends } => sheet::SheetMetalKind::Unfold {
            fixed: Some(selections::native(stationary)?),
            bends: Some(sheet::BendSet::Selected(selections::native(bends)?)),
        },
        Operation::Refold => sheet::SheetMetalKind::Refold { bends: None },
        _ => return Err("the sheet-metal statement was given another operation"),
    })
}

fn contour(operation: &Operation, sketches: SketchData<'_>) -> Projected<sheet::SheetMetalKind> {
    let Operation::Contour {
        profile,
        direction,
        distance,
        thickness,
        inside_radius,
        side,
        neutral,
    } = operation
    else {
        return Err("the contour statement was given another operation");
    };
    if neutral.is_some() {
        return Err(NEUTRAL);
    }
    let sketch = match profile {
        ProfileRead::Entities { sketch, .. }
        | ProfileRead::Selection { sketch, .. }
        | ProfileRead::Regions { sketch, .. } => sketch,
        ProfileRead::Native(_) => {
            return Err("the contour profile has no oriented sketch plane");
        }
    };
    let (_, normal, _) = sketches
        .sketches
        .iter()
        .find(|item| &item.id == sketch)
        .and_then(|item| item.placement.resolved())
        .ok_or("the contour sketch plane is unresolved")?;
    let normal =
        UnitVector3::normalized_nonzero(normal).ok_or("the contour normal is degenerate")?;
    let travel = swept::direction(FeatureDirection3::from(*direction))?
        .resolved
        .ok_or("the contour direction is unresolved")?;
    let reversed = if travel == normal {
        false
    } else if travel == normal.reversed() {
        true
    } else {
        return Err("the contour direction differs from both senses of its sketch normal");
    };
    let amount = Length::new(distance.get()).ok_or("the contour span is invalid")?;
    let (start, end) = if reversed {
        (Limit::Amount(Dimension::Literal(amount)), Limit::AtOrigin)
    } else {
        (Limit::AtOrigin, Limit::Amount(Dimension::Literal(amount)))
    };
    let thickness = Some(match *side {
        ContourSide::Centered => Thickness::Symmetric(Dimension::Literal(*thickness)),
        ContourSide::Left => Thickness::OneSide {
            value: Some(Dimension::Literal(*thickness)),
            side: Some(WallSide::Left),
        },
        ContourSide::Right => Thickness::OneSide {
            value: Some(Dimension::Literal(*thickness)),
            side: Some(WallSide::Right),
        },
    });
    let radius = PositiveLength::new(inside_radius.get())
        .map(Dimension::Literal)
        .ok_or("the zero contour radius is outside the v11 radius contract")?;
    Ok(sheet::SheetMetalKind::ContourFlange {
        profile: selections::state_profile(Some(profile), sketches)?,
        edges: None,
        width: None,
        extent: Some(Span::Between {
            start: Box::new(start),
            end: Box::new(end),
        }),
        thickness,
        bend: sheet::BendSpec {
            radius: Some(radius),
            radius_side: Some(sheet::RadiusSide::Inside),
            relief: None,
        },
        vertex_bends: Vec::new(),
        rule: None,
    })
}
