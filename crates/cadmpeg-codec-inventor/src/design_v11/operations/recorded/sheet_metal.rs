// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal operations.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal as sheet;
use cadmpeg_ir::design::options::{Thickness, WallSide};
use cadmpeg_ir::design::selection::{Members, OrderedSelection, Picked, Picks};
use cadmpeg_ir::scalar::{Length, PositiveLength};
use cadmpeg_ir::units::{NonzeroVector3, UnitVector3};

use crate::feature::maps::ProfileRead;
use crate::feature::operation::operands::PlateSide;
use crate::feature::operation::Operation;

use super::super::selections::SketchData;
use super::super::{selections, swept, Projected};

pub(super) const NEUTRAL: &str =
    "the contour flange has a feature-local neutral factor outside its v11 contract";

pub(super) fn native_options(
    operation: &Operation,
) -> Projected<cadmpeg_ir::design::options::NativeOptions> {
    use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
    let attachment = match operation {
        Operation::AttachedPlate { attachment, .. } => Some(attachment),
        Operation::WallWithUnreadAttachment { selection, .. } => selection.as_ref(),
        Operation::Bend(bend) => Some(&bend.attachment),
        _ => None,
    };
    let mut options = NativeOptions::new();
    if let Some(attachment) = attachment {
        options.insert(
            cadmpeg_ir::codec_name!("inventor:attachment_edges"),
            NativeOption::OrderedSelection(selections::edges(attachment)?),
        );
    }
    if let Operation::UnchangedBend { inside_radius, .. } = operation {
        options.insert(
            cadmpeg_ir::codec_name!("inventor:inside_radius"),
            NativeOption::Length(Dimension::Literal(
                Length::new(inside_radius.get()).ok_or("the bend inside radius is invalid")?,
            )),
        );
    }
    let controls = match operation {
        Operation::Bend(bend) => Some((&bend.relief, bend.transition)),
        Operation::BendWithUnreadLine {
            controls: Some(controls),
            ..
        }
        | Operation::UnchangedBend {
            controls: Some(controls),
            ..
        } => Some((&controls.relief, controls.transition)),
        _ => None,
    };
    if let Some((relief, transition)) = controls {
        for (key, value) in [
            (
                cadmpeg_ir::codec_name!("inventor:relief_width"),
                relief.width.get(),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:relief_depth"),
                relief.depth.get(),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:minimum_remnant"),
                relief.minimum_remnant.get(),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:seam_gap"),
                relief.seam_gap.get(),
            ),
            (
                cadmpeg_ir::codec_name!("inventor:transition_radius"),
                transition.get(),
            ),
        ] {
            options.insert(
                key,
                NativeOption::Length(Dimension::Literal(
                    Length::new(value).ok_or("the bend control length is invalid")?,
                )),
            );
        }
    }
    Ok(options)
}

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
        Operation::WallWithUnreadAttachment {
            profile,
            thickness,
            side,
            ..
        } => sheet::SheetMetalKind::Wall {
            profile: selections::state_profile(Some(profile), sketches)?,
            thickness: Some(Dimension::Literal(*thickness)),
            side: side.map(normal),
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
            let profile = selections::state_profile(Some(profile), sketches)?;
            if !matches!(
                &profile.picks,
                cadmpeg_ir::design::selection::Picks::Named(items) if !items.as_slice().is_empty()
            ) {
                return Err("the attached plate profile is unresolved");
            }
            sheet::SheetMetalKind::AttachedPlate {
                profile,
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
        Operation::BendWithUnreadLine {
            native,
            inside_radius,
            ..
        } => unread_bend(native, *inside_radius)?,
        Operation::UnchangedBend { plate, .. } => {
            let wall = nodes
                .stated()
                .find(|(node, _)| node.id == plate.plate)
                .map(|(_, operation)| operation)
                .ok_or("the unchanged bend wall is absent")?;
            if !matches!(wall, Operation::Wall { .. }) {
                return Err("the unchanged bend wall has a different kind");
            }
            kind(wall, sketches, nodes)?;
            sheet::SheetMetalKind::UnchangedBend {
                plate: plate.plate.clone(),
            }
        }
        Operation::CornerSeam { edges, seam } => corner_seam(edges, seam.as_deref(), nodes)?,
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

fn corner_seam(
    edges: &crate::feature::operation::operands::EdgeRead,
    seam: Option<&crate::feature::operation::operands::SeamRead>,
    nodes: crate::feature::node::Nodes<'_>,
) -> Projected<sheet::SheetMetalKind> {
    let native = || {
        sheet::SheetMetalKind::Native(cadmpeg_core::nonblank_literal!(
            "inventor:SheetMetalCornerSeam"
        ))
    };
    let (Some(seam), Ok(selection)) = (seam, attachment_edges(edges, nodes)) else {
        return Ok(native());
    };
    let Picks::Named(members) = selection.picks else {
        return Ok(native());
    };
    let Ok([first, second]) = <[Picked; 2]>::try_from(members.into_vec()) else {
        return Ok(native());
    };
    let edge = |pick: Picked| -> Projected<cadmpeg_ir::design::selection::SetSelection> {
        selections::set(OrderedSelection {
            at: selection.at.clone(),
            picks: Picks::Named(Members::new(vec![pick])?),
            native: selection.native.clone(),
        })
    };
    Ok(sheet::SheetMetalKind::CornerSeam {
        corners: vec![[edge(first)?, edge(second)?]],
        seam: seam.form.clone(),
        relief: seam.relief.clone(),
        rule: None,
    })
}

fn unread_bend(
    native: &str,
    inside_radius: cadmpeg_ir::scalar::NonNegativeLength,
) -> Projected<sheet::SheetMetalKind> {
    Ok(sheet::SheetMetalKind::Bend {
        line: selections::native(native)?,
        angle: None,
        radius: Some(Dimension::Literal(inside_radius)),
        radius_side: Some(sheet::RadiusSide::Inside),
        flat_length: None,
        zone: None,
        line_face: None,
        fixed_side: None,
    })
}

fn contour(operation: &Operation, sketches: SketchData<'_>) -> Projected<sheet::SheetMetalKind> {
    let Operation::Contour {
        profile,
        direction,
        distance,
        thickness,
        inside_radius,
        neutral,
        attachment,
        side,
    } = operation
    else {
        return Err("the contour statement was given another operation");
    };
    if neutral.is_some() {
        return Err(NEUTRAL);
    }
    let extent = if attachment.is_none() {
        Some(contour_extent(profile, *direction, *distance, sketches)?)
    } else {
        None
    };
    let thickness = Some(Thickness::OneSide {
        value: Some(Dimension::Literal(*thickness)),
        side: Some(match side {
            PlateSide::Forward => WallSide::Right,
            PlateSide::Reverse => WallSide::Left,
        }),
    });
    Ok(sheet::SheetMetalKind::ContourFlange {
        profile: selections::state_profile(Some(profile), sketches)?,
        edges: attachment
            .as_ref()
            .map(|attachment| {
                selections::grouped(
                    attachment
                        .selectors
                        .iter()
                        .map(|selector| selections::source_pick(*selector))
                        .collect(),
                    &attachment.native,
                )
            })
            .transpose()?,
        width: None,
        extent,
        thickness,
        bend: sheet::BendSpec {
            radius: Some(Dimension::Literal(*inside_radius)),
            radius_side: Some(sheet::RadiusSide::Inside),
            ..sheet::BendSpec::new()
        },
        vertex_bends: Vec::new(),
        rule: None,
    })
}

fn contour_extent(
    profile: &ProfileRead,
    direction: UnitVector3,
    distance: PositiveLength,
    sketches: SketchData<'_>,
) -> Projected<Span<Length>> {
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
    let travel = swept::direction(NonzeroVector3::from(direction))?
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
    let span = Span::one_side(Limit::Amount(Dimension::Literal(amount)));
    Ok(if reversed { span.turned() } else { span })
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
) -> Projected<OrderedSelection> {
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
