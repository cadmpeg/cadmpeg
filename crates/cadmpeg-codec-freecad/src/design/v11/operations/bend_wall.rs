// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal walls stated from the records their properties stored.

use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, BendSet, BendSpec, CornerSeamForm, Flange, FlangeHeight, FlangeWidth,
    RadiusSide, Relief, ReliefShape, SheetMetal, SheetMetalKind,
};
use cadmpeg_ir::design::selection::SetSelection;

use crate::design::bend_wall::flat::FlatState;
use crate::design::bend_wall::{ReadWall, ReliefLabel};
use crate::design::operand::ReadSelection;

use super::{
    Anchor, Dimension, FeatureOperation, FreecadLossCode, Length, LossNote, Member, NativeOption,
    NativeOptions, Picks, Position, Stating,
};

pub(super) fn k_factor_allowance(
    stating: &Stating<'_>,
    name: &str,
    option_key: cadmpeg_ir::design::names::CodecName,
    k_factor: cadmpeg_ir::scalar::FiniteReal,
    native_options: &mut NativeOptions,
    dropped: &mut Vec<&'static str>,
) -> Option<BendAllowance> {
    let stated = stating.dimension(name, k_factor, k_factor.get());
    if cadmpeg_ir::design::ops::sheet_metal::k_factor_in_sheet(k_factor.get()) {
        Some(BendAllowance::KFactor(stated))
    } else {
        native_options.insert(option_key, NativeOption::Real(stated));
        dropped.push("K-factor that puts the neutral line outside the sheet");
        None
    }
}

pub(super) fn wall(
    read: &ReadWall,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    let mut native_options = NativeOptions::new();
    let allowance = read.k_factor.and_then(|k_factor| {
        k_factor_allowance(
            stating,
            "kfactor",
            cadmpeg_ir::codec_name!("fcstd:kfactor"),
            k_factor,
            &mut native_options,
            &mut dropped,
        )
    });
    let mut corner = None;
    if let Some(read) = read.corner {
        if let Some(gap) = read.open {
            corner = Some(CornerSeamForm::Open {
                gap: Some(stating.dimension("minGap", gap, gap.get())),
            });
            dropped.push("limit of the wall extension at a common corner");
        } else {
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:AutoMiter"),
                NativeOption::Bool(Dimension::Literal(true)),
            );
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:minGap"),
                NativeOption::Length(stating.dimension(
                    "minGap",
                    Length::from_assigned_real(read.min_gap),
                    read.min_gap.get(),
                )),
            );
            dropped.push("automatic miter of the walls at a common corner");
        }
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:maxExtendDist"),
            NativeOption::Length(stating.dimension(
                "maxExtendDist",
                Length::from_assigned_real(read.max_extend),
                read.max_extend.get(),
            )),
        );
    }
    if read.relief.is_none() {
        dropped.push("bend relief");
    }
    stating.note(&dropped, losses);

    let gap1 = stating.dimension("gap1", read.gaps.gap1, read.gaps.gap1.get());
    let gap2 = stating.dimension("gap2", read.gaps.gap2, read.gaps.gap2.get());
    let width = if read.gaps.is_zero() {
        FlangeWidth::Full
    } else if read.gaps.swapped {
        FlangeWidth::FromEnds {
            first: Some(gap2),
            second: Some(gap1),
        }
    } else {
        FlangeWidth::FromEnds {
            first: Some(gap1),
            second: Some(gap2),
        }
    };
    let relief = read.relief.map(|relief| Relief {
        shape: Some(ReliefShape::Native(match relief.shape {
            ReliefLabel::Rectangle => cadmpeg_core::nonblank_literal!("fcstd:Rectangle"),
            ReliefLabel::Round => cadmpeg_core::nonblank_literal!("fcstd:Round"),
        })),
        width: Some(stating.dimension("reliefw", relief.width, relief.width.get())),
        depth: Some(stating.dimension("reliefd", relief.depth, relief.depth.get())),
        ..Relief::new()
    });
    let flange = Flange {
        height: Some(FlangeHeight::Distance(stating.dimension(
            "length",
            read.length,
            read.length.get(),
        ))),
        angle: Some(stating.dimension("angle", read.angle, read.angle.get())),
        width: Some(width),
        height_datum: Some(read.datum),
        position: Some(read.position),
        corner,
        ..Flange::new(
            stating.ordered_selection(&read.edges),
            BendSpec {
                radius: Some(stating.dimension("radius", read.radius.into(), read.radius.get())),
                radius_side: Some(RadiusSide::Inside),
                relief,
                ..BendSpec::new()
            },
        )
    };
    let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
        allowance,
        native_options,
        ..SheetMetal::new(SheetMetalKind::Flange(flange))
    }));
    (operation, false)
}

pub(super) fn unfold(
    read: &ReadWall,
    flat: &FlatState,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> FeatureOperation {
    losses.push(FreecadLossCode::FeatureSheetMetalUnfoldDerived.note(format!(
        "{}: the property `unfold` is on and the stored shape is flat, so an unfold that no object stores follows the wall; the bend is {} mm long in the stored shape, its angle times the sum of its inside radius and the K-factor times the thickness, and the wall beyond it is {} mm long",
        stating.feature, flat.developed, flat.wall
    )));
    FeatureOperation::SheetMetal(Box::new(SheetMetal {
        native_options: NativeOptions::from([(
            cadmpeg_ir::codec_name!("fcstd:unfold"),
            NativeOption::Bool(stating.flag("unfold", true)),
        )]),
        ..SheetMetal::new(SheetMetalKind::Unfold {
            fixed: fixed_face(read, flat, stating),
            bends: Some(BendSet::All),
        })
    }))
}

fn fixed_face(read: &ReadWall, flat: &FlatState, stating: &Stating<'_>) -> Option<SetSelection> {
    let mut link = read.edges.links.first()?.clone()?;
    let plate = link.target.as_ref()?.feature().clone();
    if !stating.context.stated_features.contains(&plate) {
        return None;
    }
    link.subelements = vec![format!("Face{}", flat.fixed)];
    let mut face: SetSelection = stating.ordered_selection(&ReadSelection {
        property: read.edges.property.clone(),
        links: vec![Some(link)],
    });
    if matches!(face.picks, Picks::Unread) {
        return None;
    }
    face.at = Anchor::Pinned(Position::After(Member::Feature(plate)));
    face.native = None;
    Some(face)
}
