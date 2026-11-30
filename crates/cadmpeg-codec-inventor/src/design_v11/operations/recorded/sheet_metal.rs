// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal operations.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal as sheet;
use cadmpeg_ir::design::options::{Thickness, WallSide};
use cadmpeg_ir::features::geometry::FeatureDirection3;
use cadmpeg_ir::scalar::{Length, PositiveLength};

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
    nodes: crate::feature::node::Nodes<'_>,
) -> Projected<sheet::SheetMetalKind> {
    Ok(match operation {
        Operation::Contour { .. } => contour(operation, sketches)?,
        Operation::Wall {
            profile,
            thickness,
            side,
        } => sheet::SheetMetalKind::Wall {
            profile: selections::state_profile(Some(profile), sketches)?,
            thickness: Some(Dimension::Literal(*thickness)),
            side: Some(normal(*side)),
            rule: None,
        },
        Operation::AttachedPlate {
            profile,
            thickness,
            side,
            attachment: crate::feature::operation::operands::EdgeRead::Native(_),
        } => sheet::SheetMetalKind::Wall {
            profile: selections::state_profile(Some(profile), sketches)?,
            thickness: Some(Dimension::Literal(*thickness)),
            side: Some(normal(*side)),
            rule: None,
        },
        Operation::AttachedPlate {
            profile,
            thickness,
            side,
            attachment,
        } => {
            if !matches!(profile, ProfileRead::Regions { regions, .. } if !regions.is_empty()) {
                return Err("the attached plate closed sketch profile is unresolved");
            }
            sheet::SheetMetalKind::AttachedPlate {
                profile: selections::state_profile(Some(profile), sketches)?,
                thickness: Dimension::Literal(*thickness),
                side: normal(*side),
                attachment: attachment_edges(attachment, nodes)?,
            }
        }
        Operation::Bend(bend) => {
            let plate = nodes
                .stated()
                .find(|(node, _)| node.id == bend.plate)
                .map(|(_, operation)| operation)
                .ok_or("the attached bend plate is absent")?;
            if !matches!(plate, Operation::AttachedPlate { .. }) {
                return Err("the attached bend plate has a different kind");
            }
            if !matches!(
                kind(plate, sketches, nodes)?,
                sheet::SheetMetalKind::AttachedPlate { .. }
            ) {
                return Err("the attached bend plate operands are unresolved");
            }
            sheet::SheetMetalKind::AttachedBend {
                plate: bend.plate.clone(),
                attachment: attachment_edges(&bend.attachment, nodes)?,
                inside_radius: Dimension::Literal(bend.inside_radius),
                relief: sheet::AttachedRelief {
                    form: sheet::AttachedReliefForm::StyleDefault,
                    width: Dimension::Literal(bend.relief.width),
                    depth: Dimension::Literal(bend.relief.depth),
                    minimum_remnant: Dimension::Literal(bend.relief.minimum_remnant),
                    seam_gap: Dimension::Literal(bend.relief.seam_gap),
                },
                transition_form: sheet::TransitionForm::StyleDefault,
                transition_radius: Dimension::Literal(bend.transition),
            }
        }
        Operation::Corner { bend } => {
            let source = nodes
                .stated()
                .find(|(node, _)| &node.id == bend)
                .map(|(_, operation)| operation)
                .ok_or("the unchanged corner bend is absent")?;
            if !matches!(source, Operation::Bend(_)) {
                return Err("the unchanged corner bend is unresolved");
            }
            kind(source, sketches, nodes)?;
            sheet::SheetMetalKind::UnchangedCorner { bend: bend.clone() }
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
    let normal = sketches
        .sketches
        .iter()
        .find(|item| &item.id == sketch)
        .and_then(|item| item.frame.as_ref())
        .ok_or("the contour sketch plane is unresolved")?
        .z_axis;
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

fn normal(side: PlateSide) -> sheet::NormalSide {
    match side {
        PlateSide::Forward => sheet::NormalSide::Along,
        PlateSide::Reverse => sheet::NormalSide::Against,
    }
}

fn attachment_edges(
    value: &crate::feature::operation::operands::EdgeRead,
    nodes: crate::feature::node::Nodes<'_>,
) -> Projected<cadmpeg_ir::design::selection::OrderedSelection> {
    use crate::feature::operation::operands::EdgeRead;
    match value {
        EdgeRead::Native(_) => return Err("the attachment edges are unresolved"),
        EdgeRead::Generated { edges, .. } => {
            if edges.is_empty()
                || edges
                    .iter()
                    .any(|edge| !nodes.nodes.iter().any(|node| node.id == edge.feature))
            {
                return Err("the attachment producer is absent");
            }
        }
        EdgeRead::Historical { edges, .. } if edges.is_empty() => {
            return Err("the attachment edges are empty")
        }
        EdgeRead::Historical { .. } => {}
    }
    selections::edges(value)
}

#[cfg(test)]
mod tests;
