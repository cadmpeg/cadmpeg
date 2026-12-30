// SPDX-License-Identifier: Apache-2.0
//! The operands of a sheet-metal feature, stated in its operation.

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{Construction, ConstructionKind};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::Span;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendSet, ConnectBetween, FlangeHeight, SheetMetal, SheetMetalKind, StampForm, StampOutline,
};
use cadmpeg_ir::design::selection::{MemberOrder, Selection};

use super::{drawn, limit, shapes};
use crate::design_v11::selections::{construction_on, unread, unread_construction, Field, Reach};
use crate::operation::{Drawn, Operands};

pub(super) fn state(
    kind: &SheetMetalKind,
    operands: &Operands,
    reach: Reach<'_>,
) -> Result<FeatureOperation, CodecError> {
    let mut kind = kind.clone();
    fill(&mut kind, operands, reach)?;
    Ok(FeatureOperation::SheetMetal(Box::new(SheetMetal::new(
        kind,
    ))))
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
            flange.edges = reach.records_or_unread(&operands.faces, Field::Edge)?;
            if let Some(outline) = &mut flange.outline {
                *outline = section(operands, reach)?;
            }
            if let Some(FlangeHeight::UpTo { target, .. }) = &mut flange.height {
                *target = reach.records_or_unread(operands.tool.as_slice(), Field::Any)?;
            }
        }
        SheetMetalKind::Bend { line, .. } => {
            *line = reach.records_or_unread(&operands.faces, Field::BendLine)?;
        }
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
                *fixed = reach.records_or_unread(operands.tool.as_slice(), Field::Face)?;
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
                *open_edge =
                    reach.records_or_unread(operands.tool.as_slice(), Field::SketchCurve)?;
            }
            StampForm::StiffeningRib { bend, at, .. } => {
                *bend = reach.records_or_unread(operands.tool.as_slice(), Field::Face)?;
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

fn folded(
    bends: &mut Option<BendSet>,
    operands: &Operands,
    reach: Reach<'_>,
) -> Result<(), CodecError> {
    if let Some(BendSet::Selected(selected)) = bends {
        *selected = reach.records_or_unread(&operands.faces, Field::Face)?;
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
