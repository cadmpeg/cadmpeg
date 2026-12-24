// SPDX-License-Identifier: Apache-2.0
//! The operands of a sheet-metal feature, stated in its operation.

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{Construction, ConstructionKind};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::Span;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendSet, ConnectBetween, FlangeHeight, SheetMetal, SheetMetalKind, StampForm, StampOutline,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{MemberOrder, Selection};

use super::{drawn, limit, shapes};
use crate::design_v11::selections::{construction_on, unread, unread_construction, Field, Reach};
use crate::operation::{Drawn, Operands};

/// The operation of `kind`, whose selections `operands` hold.
pub(super) fn state(
    kind: &SheetMetalKind,
    operands: &Operands,
    reach: Reach<'_>,
) -> Result<FeatureOperation, CodecError> {
    let mut kind = kind.clone();
    fill(&mut kind, operands, reach)?;
    Ok(FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind,
        allowance: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

fn fill(
    kind: &mut SheetMetalKind,
    operands: &Operands,
    reach: Reach<'_>,
) -> Result<(), CodecError> {
    match kind {
        SheetMetalKind::Wall { profile, .. } => *profile = section(operands, reach)?,
        SheetMetalKind::ContourFlange {
            profile, extent, ..
        } => {
            *profile = section(operands, reach)?;
            if let (Some(ends), Some(Span::Between { start, end })) = (&operands.ends, extent) {
                **start = limit(&ends.start, reach)?;
                **end = limit(&ends.end, reach)?;
            }
        }
        SheetMetalKind::Flange(flange) => {
            flange.edges = faces(operands, Field::Edge, reach)?;
            if let Some(outline) = &mut flange.outline {
                *outline = section(operands, reach)?;
            }
            if let Some(FlangeHeight::UpTo { target, .. }) = &mut flange.height {
                *target = tool(operands, Field::Any, reach)?;
            }
        }
        SheetMetalKind::Bend { line, .. } => *line = faces(operands, Field::BendLine, reach)?,
        SheetMetalKind::Connect {
            between: ConnectBetween::Apart(sides),
            ..
        } => {
            for (side, wall) in sides.iter_mut().zip(&operands.faces) {
                *side = reach.one(wall, Field::Edge)?;
            }
        }
        SheetMetalKind::Unfold { fixed, bends } => {
            if let Some(fixed) = fixed {
                *fixed = tool(operands, Field::Face, reach)?;
            }
            folded(bends, operands, reach)?;
        }
        SheetMetalKind::Refold { bends } => folded(bends, operands, reach)?,
        SheetMetalKind::ExtrudedHole { bore, .. } => outline(bore, operands, reach)?,
        SheetMetalKind::Stamp { form, .. } => match form {
            StampForm::Raised { outline: of, .. } => outline(of, operands, reach)?,
            StampForm::Bead { path, .. } => *path = section(operands, reach)?,
            StampForm::Louver {
                profile, open_edge, ..
            } => {
                *profile = section(operands, reach)?;
                *open_edge = tool(operands, Field::SketchCurve, reach)?;
            }
            StampForm::StiffeningRib { bend, at, .. } => {
                *bend = tool(operands, Field::Face, reach)?;
                *at = placed(operands, reach)?;
            }
            StampForm::Bridge { .. } => {}
        },
        _ => {}
    }
    Ok(())
}

fn section<O: MemberOrder>(
    operands: &Operands,
    reach: Reach<'_>,
) -> Result<Selection<O>, CodecError> {
    let mut section = unread(reach.place.anchor());
    drawn(
        &mut section,
        operands.profile.as_ref(),
        Field::Profile,
        reach,
    )?;
    Ok(section)
}

fn faces<O: MemberOrder>(
    operands: &Operands,
    field: Field,
    reach: Reach<'_>,
) -> Result<Selection<O>, CodecError> {
    if operands.faces.is_empty() {
        return Ok(unread(reach.place.anchor()));
    }
    reach.records(&operands.faces, field)
}

fn tool<O: MemberOrder>(
    operands: &Operands,
    field: Field,
    reach: Reach<'_>,
) -> Result<Selection<O>, CodecError> {
    operands.tool.as_ref().map_or_else(
        || Ok(unread(reach.place.anchor())),
        |tool| reach.one(tool, field),
    )
}

fn folded(
    bends: &mut Option<BendSet>,
    operands: &Operands,
    reach: Reach<'_>,
) -> Result<(), CodecError> {
    if let Some(BendSet::Selected(selected)) = bends {
        *selected = faces(operands, Field::Face, reach)?;
    }
    Ok(())
}

fn outline(
    outline: &mut StampOutline,
    operands: &Operands,
    reach: Reach<'_>,
) -> Result<(), CodecError> {
    match outline {
        StampOutline::Profile(profile) => *profile = section(operands, reach)?,
        StampOutline::Circle { center, .. } => *center = placed(operands, reach)?,
    }
    Ok(())
}

/// The construction on the sketch that places a stamp.
fn placed<K: ConstructionKind>(
    operands: &Operands,
    reach: Reach<'_>,
) -> Result<Construction<K>, CodecError> {
    Ok(match &operands.profile {
        Some(Drawn::Sketch(pick)) => reach
            .sketch(&pick.sketch, pick.target.clone())?
            .map_or_else(
                || unread_construction(reach.place.anchor()),
                construction_on,
            ),
        Some(Drawn::Record(target)) => shapes::on(target, reach)?,
        None => unread_construction(reach.place.anchor()),
    })
}
