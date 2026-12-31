// SPDX-License-Identifier: Apache-2.0
//! Edge, face, and drilling operations.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{kinds, Construction};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::{body as body_ops, dressup as new};
use cadmpeg_ir::design::options::{Boolean, NativeOption, SheetOutput, Solidify, Thickness};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{FinitePoint3, NonzeroVector3};
use cadmpeg_ir::scalar::{Length, PositiveLength, SlopeAngle};

use crate::feature::operation::operands::{
    ChamferSize, EdgeRead, FaceRead, FilletSet, Hole, HoleEnd, HoleHead, UnreadChamfer,
};

use crate::feature::operation::DraftHold;

use super::super::{selections, swept, Projected};

fn wall(thickness: PositiveLength) -> Thickness {
    Thickness::OneSide {
        value: Some(Dimension::Literal(thickness)),
        side: None,
    }
}

pub(super) fn fillet(sets: &[FilletSet]) -> Projected<FeatureOperation> {
    Ok(FeatureOperation::Fillet(Box::new(new::Fillet {
        sets: sets
            .iter()
            .map(|set| {
                Ok(new::FilletSet::Edges {
                    edges: selections::edges(&set.edges)?,
                    section: new::FilletSection {
                        size: Some(if set.stations.is_empty() {
                            new::FilletSize::Radius(Dimension::Literal(set.radius))
                        } else {
                            let mut points = Vec::new();
                            for (point, radius, _) in &set.stations {
                                points.push(new::ValueStation {
                                    value: Some(Dimension::Literal(*radius)),
                                    ..new::ValueStation::new(new::StationAt::Point(Construction::<
                                        kinds::Point,
                                    > {
                                        resolved: Some(*point),
                                        inputs: Vec::new(),
                                        after: Vec::new(),
                                        solution: None,
                                        mode: None,
                                        resolved_in: BTreeMap::default(),
                                    }))
                                });
                            }
                            new::FilletSize::Variable(new::Stations {
                                points,
                                ..new::Stations::new()
                            })
                        }),
                        ..new::FilletSection::new()
                    },
                    spine: None,
                    hold: [None, None],
                })
            })
            .collect::<Projected<_>>()?,
        ..new::Fillet::new(new::BlendControls::default())
    })))
}

pub(super) fn chamfer(
    edges: &EdgeRead,
    size: &ChamferSize,
    flip: bool,
) -> Projected<FeatureOperation> {
    let (size, reference) = match size {
        ChamferSize::Distance(distance) | ChamferSize::Equal(distance) => (
            Some(new::ChamferSize::Distance(Dimension::Literal(*distance))),
            None,
        ),
        ChamferSize::TwoDistances {
            first,
            second,
            support,
        } => (
            Some(new::ChamferSize::Distances {
                first: Some(Dimension::Literal(*first)),
                second: Some(Dimension::Literal(*second)),
            }),
            Some(selections::selection(vec![selections::source_pick(
                support.selector,
            )])?),
        ),
        ChamferSize::DistanceAngle {
            distance,
            angle,
            support,
        } => (
            Some(new::ChamferSize::DistanceAngle {
                distance: Some(Dimension::Literal(*distance)),
                angle: Some(Dimension::Literal(*angle)),
            }),
            Some(selections::selection(vec![selections::source_pick(
                support.selector,
            )])?),
        ),
        ChamferSize::Unread { values, support } => (
            Some(match values {
                UnreadChamfer::DistanceAngle { distance, angle } => {
                    new::ChamferSize::DistanceAngle {
                        distance: Some(Dimension::Literal(*distance)),
                        angle: Some(Dimension::Literal(*angle)),
                    }
                }
                UnreadChamfer::TwoDistances { first, second } => new::ChamferSize::Distances {
                    first: Some(Dimension::Literal(*first)),
                    second: Some(Dimension::Literal(*second)),
                },
            }),
            Some(selections::native(support)?),
        ),
    };
    let flip = reference.is_none().then_some(Dimension::Literal(flip));
    Ok(FeatureOperation::Chamfer(Box::new(new::Chamfer {
        sets: vec![new::ChamferSet {
            size,
            reference,
            flip,
            ..new::ChamferSet::new(selections::set(selections::edges(edges)?)?)
        }],
        ..new::Chamfer::new(new::BlendControls::default())
    })))
}

pub(super) fn draft(
    faces: &FaceRead,
    hold: &DraftHold,
    pull: UnitVector3,
    angle: SlopeAngle,
) -> Projected<FeatureOperation> {
    let (mut fixed, mut neutral, mut native_options) = (None, None, BTreeMap::default());
    match hold {
        DraftHold::Edges(edges) => {
            fixed = Some(selections::set(selections::edges(edges)?)?);
        }
        DraftHold::Plane(target) => {
            neutral = Some(swept::plane(
                target.plane,
                target.native.as_str(),
                Some(target.source),
            )?);
        }
        DraftHold::Face { native } => {
            let native = NonBlankString::new(native).ok_or("a native selection is blank")?;
            native_options.insert(
                cadmpeg_ir::codec_name!("inventor:held_face"),
                NativeOption::Text(Dimension::Literal(native)),
            );
            native_options.insert(
                cadmpeg_ir::codec_name!("inventor:draft_mode"),
                NativeOption::Integer(Dimension::Literal(i64::from(
                    crate::feature::face_draft::MODEL_FACE_MODE,
                ))),
            );
        }
    }
    Ok(FeatureOperation::Draft(Box::new(new::Draft {
        sets: vec![new::DraftSet {
            faces: Some(selections::faces(faces)?),
            fixed,
            angle: Some(new::DraftAngle::One(Dimension::Literal(angle))),
            ..new::DraftSet::new()
        }],
        pull: Some(swept::direction(NonzeroVector3::from(pull))?),
        neutral,
        native_options,
        ..new::Draft::new()
    })))
}

fn shell_wall(value: PositiveLength, direction: Option<u16>) -> Thickness {
    use cadmpeg_ir::design::options::WallSide;
    match direction {
        Some(2) => Thickness::Symmetric(Dimension::Literal(value)),
        Some(0 | 1) => Thickness::OneSide {
            value: Some(Dimension::Literal(value)),
            side: Some(if direction == Some(0) {
                WallSide::Inside
            } else {
                WallSide::Outside
            }),
        },
        _ => wall(value),
    }
}

pub(super) fn shell(
    removed: &FaceRead,
    thickness: PositiveLength,
    direction: Option<u16>,
    overrides: &[(FaceRead, PositiveLength, String)],
) -> Projected<FeatureOperation> {
    Ok(FeatureOperation::Shell(Box::new(new::ShellFeature {
        thickness: Some(shell_wall(thickness, direction)),
        faces: overrides
            .iter()
            .map(|(faces, value, _)| {
                Ok(new::FaceThickness {
                    thickness: Some(Dimension::Literal(*value)),
                    ..new::FaceThickness::new(selections::faces(faces)?)
                })
            })
            .collect::<Projected<_>>()?,
        ..new::ShellFeature::new(selections::faces(removed)?)
    })))
}

pub(super) fn thicken(
    faces: &FaceRead,
    thickness: PositiveLength,
    controls: Option<(Option<u16>, u16)>,
) -> Projected<FeatureOperation> {
    Ok(FeatureOperation::Thicken(Box::new(new::Thicken {
        thickness: Some(match controls.and_then(|c| c.0) {
            Some(2) => Thickness::Symmetric(Dimension::Literal(thickness)),
            Some(side) => Thickness::OneSide {
                value: Some(Dimension::Literal(thickness)),
                side: Some(if side == 1 {
                    cadmpeg_ir::design::options::WallSide::Inside
                } else {
                    cadmpeg_ir::design::options::WallSide::Outside
                }),
            },
            None => wall(thickness),
        }),
        boolean: Some(super::super::swept::boolean(match controls.map(|c| c.1) {
            Some(1) => crate::feature::operation::BodyBoolean::NewBody,
            Some(2) => crate::feature::operation::BodyBoolean::Cut,
            _ => crate::feature::operation::BodyBoolean::Join,
        })),
        ..new::Thicken::new(selections::faces(faces)?)
    })))
}

pub(super) fn offset(
    faces: &FaceRead,
    distance: Length,
    unread_controls: bool,
) -> Projected<FeatureOperation> {
    Ok(FeatureOperation::Offset(Box::new(new::Offset {
        sets: vec![new::OffsetSet {
            distance: Some(Dimension::Literal(distance)),
            ..new::OffsetSet::new(selections::faces(faces)?)
        }],
        ..new::Offset::new(if unread_controls {
            new::OffsetResult::Copy(SheetOutput {
                solid: Some(Solidify::Sheet),
                boolean: Some(Boolean::NewBody),
                ..SheetOutput::new()
            })
        } else {
            new::OffsetResult::Move {}
        })
    })))
}

pub(super) fn delete_faces(faces: &FaceRead) -> Projected<FeatureOperation> {
    Ok(FeatureOperation::DeleteFaces(Box::new(
        body_ops::DeleteFaces::new(selections::faces(faces)?),
    )))
}

pub(super) fn move_faces(
    faces: &FaceRead,
    direction: UnitVector3,
    distance: Length,
) -> Projected<FeatureOperation> {
    Ok(FeatureOperation::MoveFaces(Box::new(
        body_ops::MoveFaces::new(
            selections::faces(faces)?,
            body_ops::Transformation {
                steps: vec![body_ops::TransformStep::Translate {
                    direction: swept::direction(NonzeroVector3::from(direction))?,
                    distance: Some(Dimension::Literal(distance)),
                }],
                ..body_ops::Transformation::new()
            },
        ),
    )))
}

/// The native options that keep the designation and the class of a thread
/// with no stored standard, which no size can name.
fn unsized_thread<'a>(
    standard: Option<&NonBlankString>,
    designation: Option<&'a NonBlankString>,
    class: Option<&'a NonBlankString>,
) -> impl Iterator<Item = (CodecName, NativeOption)> + 'a {
    let lost = standard.is_none();
    [
        (
            cadmpeg_ir::codec_name!("inventor:thread_designation"),
            designation,
        ),
        (cadmpeg_ir::codec_name!("inventor:thread_class"), class),
    ]
    .into_iter()
    .filter(move |_| lost)
    .filter_map(|(key, text)| Some((key, NativeOption::Text(Dimension::Literal(text?.clone())))))
}

pub(super) fn hole(hole: &Hole) -> Projected<FeatureOperation> {
    let center = |point: &FinitePoint3| Construction::<kinds::Point> {
        resolved: Some(*point),
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved_in: BTreeMap::default(),
    };
    Ok(FeatureOperation::Hole(Box::new(new::Hole {
        direction: Some(swept::direction(NonzeroVector3::from(hole.direction))?),
        extent: match &hole.end {
            HoleEnd::Blind(length) => Some(Limit::Amount(Dimension::Literal(
                Length::new(length.get()).ok_or("the length is invalid")?,
            ))),
            HoleEnd::ThroughNext => None,
            HoleEnd::ThroughAll => Some(Limit::ThroughAll),
            HoleEnd::ToPlane { plane, native } => {
                Some(Limit::ToPlane(swept::plane(*plane, native.as_str(), None)?))
            }
            HoleEnd::ToFace { native } => Some(Limit::ToGeometry {
                target: selections::native(native)?,
                offset: None,
                extend: None,
                far: None,
            }),
        },
        thread: hole.thread.as_ref().map(|fields| new::ThreadSpec {
            standard: fields.standard.as_ref().map(|standard| new::StandardSize {
                class: fields.class.clone(),
                ..new::StandardSize::sized(standard.clone(), fields.designation.clone())
            }),
            minor_diameter: fields.minor_diameter.map(Dimension::Literal),
            pitch: fields.pitch.map(Dimension::Literal),
            ..new::ThreadSpec::new()
        }),
        targets: Some(cadmpeg_ir::design::options::Targets::unread(
            cadmpeg_ir::design::selection::Anchor::Input,
        )),
        native_options: hole
            .thread
            .iter()
            .flat_map(|fields| {
                unsized_thread(
                    fields.standard.as_ref(),
                    fields.designation.as_ref(),
                    fields.class.as_ref(),
                )
            })
            .collect(),
        ..new::Hole::new(
            new::HolePositions::Placed(hole.points.iter().map(center).collect()),
            new::HoleShape::Bore(bore(&hole.head, hole.diameter)),
        )
    })))
}

fn bore(head: &HoleHead, diameter: PositiveLength) -> new::Bore {
    let tip = |angle| new::HoleBottom::DrillPoint {
        angle: Some(Dimension::Literal(angle)),
        depth_to: None,
    };
    let (head, bottom) = match *head {
        HoleHead::Simple => (new::HoleHead::Plain, Some(new::HoleBottom::Flat)),
        HoleHead::SimpleDrilled { tip: angle } => (new::HoleHead::Plain, Some(tip(angle))),
        HoleHead::Countersink { diameter, angle } => (
            new::HoleHead::Countersink(new::Cone {
                diameter: Some(Dimension::Literal(diameter)),
                angle: Some(Dimension::Literal(angle)),
                ..new::Cone::new()
            }),
            None,
        ),
        HoleHead::Counterbore { diameter, depth } => (
            new::HoleHead::Counterbore {
                diameter: Some(Dimension::Literal(diameter)),
                depth: Some(Dimension::Literal(depth)),
            },
            Some(new::HoleBottom::Flat),
        ),
        HoleHead::CounterboreDrilled {
            diameter,
            depth,
            tip: angle,
        } => (
            new::HoleHead::Counterbore {
                diameter: Some(Dimension::Literal(diameter)),
                depth: Some(Dimension::Literal(depth)),
            },
            Some(tip(angle)),
        ),
    };
    new::Bore {
        diameter: Some(Dimension::Literal(diameter)),
        head: Some(head),
        bottom,
        ..new::Bore::new()
    }
}

pub(super) fn thread(
    face: &FaceRead,
    diameter: Option<PositiveLength>,
    pitch: Option<PositiveLength>,
    standard: Option<&NonBlankString>,
    designation: Option<&NonBlankString>,
) -> Projected<FeatureOperation> {
    let spec = new::ThreadSpec {
        standard: standard
            .map(|standard| new::StandardSize::sized(standard.clone(), designation.cloned())),
        major_diameter: diameter.map(Dimension::Literal),
        pitch: pitch.map(Dimension::Literal),
        ..new::ThreadSpec::new()
    };
    Ok(FeatureOperation::Thread(Box::new(new::Thread {
        native_options: unsized_thread(standard, designation, None).collect(),
        ..new::Thread::new(selections::faces(face)?, spec)
    })))
}
