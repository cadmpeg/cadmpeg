// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal walls stated from the records their properties stored.

use std::collections::BTreeMap;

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

/// The flange of `read`, and whether a stored operand is not in it.
pub(super) fn wall(
    read: &ReadWall,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    let mut native_options = NativeOptions::new();
    let mut allowance = None;
    if let Some(k_factor) = read.k_factor {
        let stated = stating.dimension("kfactor", k_factor, k_factor.get());
        if (0.0..=1.0).contains(&k_factor.get()) {
            allowance = Some(BendAllowance::KFactor(stated));
        } else {
            native_options.insert(
                cadmpeg_ir::codec_name!("fcstd:kfactor"),
                NativeOption::Real(stated),
            );
            dropped.push("K-factor that puts the neutral line outside the sheet");
        }
    }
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
        width_ratio: None,
        depth: Some(stating.dimension("reliefd", relief.depth, relief.depth.get())),
    });
    let flange = Flange {
        edges: stating.ordered_selection(&read.edges),
        height: Some(FlangeHeight::Distance(stating.dimension(
            "length",
            read.length,
            read.length.get(),
        ))),
        angle: Some(stating.dimension("angle", read.angle, read.angle.get())),
        width: Some(width),
        bend: BendSpec {
            radius: Some(stating.dimension("radius", read.radius.into(), read.radius.get())),
            radius_side: Some(RadiusSide::Inside),
            relief,
        },
        rule: None,
        height_datum: Some(read.datum),
        position: Some(read.position),
        corner,
        outline: None,
    };
    let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind: SheetMetalKind::Flange(flange),
        allowance,
        native_options,
        source_settings: BTreeMap::new(),
    }));
    (operation, false)
}

/// The unfold of `read`, whose object stores the flat state `flat`.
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
        kind: SheetMetalKind::Unfold {
            fixed: fixed_face(read, flat, stating),
            bends: Some(BendSet::All),
        },
        // The wall states the allowance of its bend.
        allowance: None,
        native_options: NativeOptions::from([(
            cadmpeg_ir::codec_name!("fcstd:unfold"),
            NativeOption::Bool(stating.flag("unfold", true)),
        )]),
        source_settings: BTreeMap::new(),
    }))
}

/// The face of the plate that stays in place, in the state that the plate
/// leaves. `None` where the design does not hold the plate.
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
