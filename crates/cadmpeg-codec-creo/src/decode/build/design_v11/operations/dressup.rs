// SPDX-License-Identifier: Apache-2.0
//! Rounds, chamfers, holes, drafts and thickened faces.

use cadmpeg_core::CodecError;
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
use cadmpeg_ir::design::selection::Anchor;

use crate::decode::operation::{self, Faces, HoleForm, HolePlacement, Round, ThickenSide};

use super::super::options;
use super::{selections, swept, Projected, Stated};

fn controls() -> BlendControls {
    BlendControls {
        corner_style: None,
        corners: Vec::new(),
        limits: Vec::new(),
        keep: None,
        transitions: Vec::new(),
        overflow: None,
        keep_features: None,
        round_corners: None,
    }
}

pub(super) fn round(
    value: &Round,
    holder: &FeatureId,
    stated: &Stated<'_>,
    native_options: NativeOptions,
) -> Projected {
    let size = value
        .radius
        .map(|radius| FilletSize::Radius(Dimension::Literal(radius)));
    Projected {
        partial: size.is_none(),
        operation: FeatureOperation::Fillet(Box::new(Fillet {
            sets: vec![FilletSet::Edges {
                edges: selections::edges(&value.edges, holder, stated)
                    .unwrap_or_else(selections::unread),
                section: FilletSection {
                    size,
                    profile: None,
                    weight: None,
                },
                spine: None,
                hold: [None, None],
            }],
            controls: controls(),
            native_options,
            source_settings: NativeOptions::new(),
        })),
    }
}

pub(super) fn chamfer(
    value: &operation::Chamfer,
    holder: &FeatureId,
    stated: &Stated<'_>,
    native_options: NativeOptions,
) -> Projected {
    let size = value
        .distance
        .map(|distance| ChamferSize::Distance(Dimension::Literal(distance)));
    Projected {
        partial: size.is_none(),
        operation: FeatureOperation::Chamfer(Box::new(Chamfer {
            sets: vec![ChamferSet {
                edges: selections::edges(&value.edges, holder, stated)
                    .unwrap_or_else(selections::unread),
                size,
                reference: None,
                flip: None,
                measure: None,
            }],
            controls: controls(),
            native_options,
            source_settings: NativeOptions::new(),
        })),
    }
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

fn hole_direction(placements: &[HolePlacement]) -> Option<cadmpeg_ir::units::UnitVector3> {
    let mut directions = placements.iter().map(|placement| match placement {
        HolePlacement::Directed { direction, .. } => {
            cadmpeg_ir::units::UnitVector3::normalized_nonzero((*direction).into())
        }
        HolePlacement::Axis { .. } => None,
    });
    let direction = directions.next()??;
    directions
        .all(|other| other == Some(direction))
        .then_some(direction)
}

/// Project hole positions and a common drilling direction.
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
            positions: HolePositions::Placed(positions),
            start: value
                .entry
                .as_ref()
                .and_then(|entry| selections::faces(entry, holder, stated)),
            direction: hole_direction(&value.placements)
                .map(|direction| selections::unread_construction(Some(direction))),
            shape: HoleShape::Bore(Bore {
                diameter: value.diameter.map(Dimension::Literal),
                head: head(value.form),
                taper: None,
                bottom: bottom(value),
                near_chamfer: None,
                neck_chamfer: None,
                far_chamfer: None,
            }),
            extent: value.depth.and_then(swept::amount).map(Limit::Amount),
            standard: None,
            thread: None,
            targets: Some(Targets::unread(Anchor::Input)),
            series: Vec::new(),
            native_options,
            source_settings: NativeOptions::new(),
        })),
    })
}

/// A draft about the plane of a face. Its faces, its pull and its angle are
/// not read.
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
                fixed: None,
                angle: None,
            }],
            pull: None,
            neutral: Some(selections::built(vec![input], None)),
            parting: None,
            steps: None,
            native_options,
            source_settings: NativeOptions::new(),
        })),
    }
}

/// Thickened faces. How the result combines with the bodies of the model is
/// not read.
pub(super) fn thicken(
    value: &operation::Thicken,
    holder: &FeatureId,
    stated: &Stated<'_>,
    native_options: NativeOptions,
) -> Projected {
    Projected {
        partial: true,
        operation: FeatureOperation::Thicken(Box::new(Thicken {
            faces: selections::faces(&value.faces, holder, stated)
                .unwrap_or_else(selections::unread),
            thickness: value.offset.map(|(offset, side)| Thickness::OneSide {
                value: Some(Dimension::Literal(offset)),
                side: Some(match side {
                    ThickenSide::Forward => WallSide::Outside,
                    ThickenSide::Reverse => WallSide::Inside,
                }),
            }),
            join: None,
            boolean: None,
            native_options,
            source_settings: NativeOptions::new(),
        })),
    }
}

/// Project the removed faces and model-unit wall thickness of a shell.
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
        partial: matches!(removed, Faces::Unread | Faces::Native(_))
            || thickness.is_none()
            || side.is_none(),
        operation: FeatureOperation::Shell(Box::new(
            cadmpeg_ir::design::ops::dressup::ShellFeature {
                bodies: None,
                removed: selection.unwrap_or_else(selections::unread),
                thickness: (thickness.is_some() || side.is_some()).then(|| Thickness::OneSide {
                    value: thickness.map(Dimension::Literal),
                    side,
                }),
                faces: Vec::new(),
                join: None,
                face_meeting: None,
                native_options,
                source_settings: NativeOptions::new(),
            },
        )),
    }
}
