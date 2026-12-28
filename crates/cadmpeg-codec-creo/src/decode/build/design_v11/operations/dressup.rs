// SPDX-License-Identifier: Apache-2.0
//! Rounds, chamfers, holes, drafts and thickened faces.

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::construction::{
    ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Bore, Chamfer, ChamferSet, ChamferSize, Draft, DraftSet, Fillet, FilletSection,
    FilletSet, FilletSize, Hole, HoleBottom, HoleHead, HolePositions, HoleShape, Thicken,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, Targets, Thickness, WallSide};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, Selection};
use cadmpeg_ir::scalar::PositiveLength;

use crate::decode::operation::{self, Edges, Faces, HoleForm, HolePlacement, Round, ThickenSide};

use super::super::options;
use super::{selections, swept, Projected, Stated};

fn edge_dressup<O: MemberOrder>(
    edges: &Edges,
    length: Option<PositiveLength>,
    holder: &FeatureId,
    stated: &Stated<'_>,
    build: impl FnOnce(Selection<O>, Option<Dimension<PositiveLength>>) -> FeatureOperation,
) -> Projected {
    let edges = selections::edges(edges, holder, stated).unwrap_or_else(selections::unread);
    Projected {
        partial: length.is_none(),
        operation: build(edges, length.map(Dimension::Literal)),
    }
}

pub(super) fn round(
    value: &Round,
    holder: &FeatureId,
    stated: &Stated<'_>,
    native_options: NativeOptions,
) -> Projected {
    edge_dressup(&value.edges, value.radius, holder, stated, |edges, size| {
        FeatureOperation::Fillet(Box::new(Fillet {
            sets: vec![FilletSet::Edges {
                edges,
                section: FilletSection {
                    size: size.map(FilletSize::Radius),
                    ..FilletSection::new()
                },
                spine: None,
                hold: [None, None],
            }],
            native_options,
            ..Fillet::new(BlendControls::default())
        }))
    })
}

pub(super) fn chamfer(
    value: &operation::Chamfer,
    holder: &FeatureId,
    stated: &Stated<'_>,
    native_options: NativeOptions,
) -> Projected {
    edge_dressup(
        &value.edges,
        value.distance,
        holder,
        stated,
        |edges, size| {
            FeatureOperation::Chamfer(Box::new(Chamfer {
                sets: vec![ChamferSet {
                    size: size.map(ChamferSize::Distance),
                    ..ChamferSet::new(edges)
                }],
                native_options,
                ..Chamfer::new(BlendControls::default())
            }))
        },
    )
}

fn head(form: HoleForm) -> Option<HoleHead> {
    Some(match form {
        HoleForm::Simple | HoleForm::Drilled { .. } => HoleHead::Plain,
        HoleForm::Counterbore { diameter, depth } => HoleHead::Counterbore {
            diameter: diameter.map(Dimension::Literal),
            depth: depth.map(Dimension::Literal),
        },
        HoleForm::Unread => return None,
    })
}

fn bottom(value: &operation::Hole) -> Option<HoleBottom> {
    match (value.form, value.flat_bottom) {
        (HoleForm::Drilled { point_angle }, false) => Some(HoleBottom::DrillPoint {
            angle: Some(Dimension::Literal(point_angle)),
            depth_to: None,
        }),
        (HoleForm::Drilled { .. }, true) | (_, false) => None,
        (_, true) => Some(HoleBottom::Flat),
    }
}

fn hole_direction(placements: &[HolePlacement]) -> Option<cadmpeg_ir::scalar::UnitVector3> {
    let directions = placements.iter().map(|placement| match placement {
        HolePlacement::Directed { direction, .. } => {
            cadmpeg_ir::scalar::UnitVector3::normalized_nonzero((*direction).into())
        }
        HolePlacement::Axis { .. } => None,
    });
    crate::uniqueness::all_equal(directions).flatten()
}

pub(super) fn hole(
    value: &operation::Hole,
    holder: &FeatureId,
    stated: &Stated<'_>,
    mut native_options: NativeOptions,
) -> Result<Projected, CodecError> {
    let mut positions = Vec::new();
    let mut axes = Vec::new();
    for placement in &value.placements {
        let (point, axis, resolved) = match placement {
            HolePlacement::Directed {
                position,
                direction,
            } => (position, direction, Some(*position)),
            HolePlacement::Axis { origin, axis } => (origin, axis, None),
        };
        positions.push(selections::unread_construction(resolved));
        axes.push(NativeOption::List(vec![
            NativeOption::Point(*point),
            NativeOption::Vector((*axis).into()),
        ]));
    }
    if positions.is_empty() {
        positions.push(selections::unread_construction(None));
    } else {
        native_options.insert(options::key("bore_axes")?, NativeOption::List(axes));
    }
    Ok(Projected {
        partial: true,
        operation: FeatureOperation::Hole(Box::new(Hole {
            start: value
                .entry
                .as_ref()
                .and_then(|entry| selections::faces(entry, holder, stated)),
            direction: hole_direction(&value.placements)
                .map(|direction| selections::unread_construction(Some(direction))),
            extent: value.depth.and_then(swept::amount).map(Limit::Amount),
            targets: Some(Targets::unread(Anchor::Input)),
            native_options,
            ..Hole::new(
                HolePositions::Placed(positions),
                HoleShape::Bore(Bore {
                    diameter: value.diameter.map(Dimension::Literal),
                    head: head(value.form),
                    bottom: bottom(value),
                    ..Bore::new()
                }),
            )
        })),
    })
}

pub(super) fn draft(
    neutral: &Faces,
    holder: &FeatureId,
    stated: &Stated<'_>,
    native_options: NativeOptions,
) -> Projected {
    let input = match selections::faces(neutral, holder, stated) {
        Some(face) => ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(face)),
            value: None,
            reversed: None,
        },
        None => selections::unread_input(),
    };
    Projected {
        partial: true,
        operation: FeatureOperation::Draft(Box::new(Draft {
            sets: vec![DraftSet {
                faces: Some(selections::unread()),
                ..DraftSet::new()
            }],
            neutral: Some(Construction::new(vec![input], None)),
            native_options,
            ..Draft::new()
        })),
    }
}

pub(super) fn thicken(
    value: &operation::Thicken,
    holder: &FeatureId,
    stated: &Stated<'_>,
    native_options: NativeOptions,
) -> Projected {
    Projected {
        partial: true,
        operation: FeatureOperation::Thicken(Box::new(Thicken {
            thickness: value.offset.map(|(offset, side)| Thickness::OneSide {
                value: Some(Dimension::Literal(offset)),
                side: Some(match side {
                    ThickenSide::Forward => WallSide::Outside,
                    ThickenSide::Reverse => WallSide::Inside,
                }),
            }),
            native_options,
            ..Thicken::new(
                selections::faces(&value.faces, holder, stated).unwrap_or_else(selections::unread),
            )
        })),
    }
}

pub(super) fn shell(
    removed: &Faces,
    thickness: Option<cadmpeg_ir::scalar::PositiveLength>,
    side: Option<WallSide>,
    holder: &FeatureId,
    stated: &Stated<'_>,
    native_options: NativeOptions,
) -> Projected {
    let selection = selections::faces(removed, holder, stated);
    Projected {
        partial: *removed == Faces::Unread
            || removed.is_native()
            || thickness.is_none()
            || side.is_none(),
        operation: FeatureOperation::Shell(Box::new(
            cadmpeg_ir::design::ops::dressup::ShellFeature {
                thickness: (thickness.is_some() || side.is_some()).then(|| Thickness::OneSide {
                    value: thickness.map(Dimension::Literal),
                    side,
                }),
                native_options,
                ..cadmpeg_ir::design::ops::dressup::ShellFeature::new(
                    selection.unwrap_or_else(selections::unread),
                )
            },
        )),
    }
}
