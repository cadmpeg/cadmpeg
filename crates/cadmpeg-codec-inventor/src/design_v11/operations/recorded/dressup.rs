// SPDX-License-Identifier: Apache-2.0
//! Edge, face, and drilling operations.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{kinds, Construction};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::{body as body_ops, dressup as new};
use cadmpeg_ir::design::options::{Boolean, SheetOutput, Solidify, Thickness};
use cadmpeg_ir::scalar::{Length, PositiveLength};
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FinitePoint3, NonzeroVector3};

use crate::feature::operation::operands::{
    ChamferSize, EdgeRead, FaceRead, FilletSet, Hole, HoleEnd, HoleHead, UnreadChamfer,
};

use super::super::{selections, swept, Projected};

fn controls() -> new::BlendControls {
    new::BlendControls {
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

/// A wall whose side the record does not state.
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
                            let [edge] = set.edges.input_edges() else {
                                return Err("variable fillet requires one proven input edge");
                            };
                            let mut points = Vec::new();
                            for (point, radius, _) in &set.stations {
                                if !station_on_endpoint(*point, &edge.sample) {
                                    return Err("variable fillet station is off the picked edge");
                                }
                                points.push(new::ValueStation {
                                    at: new::StationAt::Point(Construction::<kinds::Point> {
                                        resolved: Some(*point),
                                        inputs: Vec::new(),
                                        after: Vec::new(),
                                        solution: None,
                                        mode: None,
                                        resolved_in: BTreeMap::default(),
                                    }),
                                    value: Some(Dimension::Literal(
                                        cadmpeg_ir::scalar::NonNegativeLength::new(radius.get())
                                            .ok_or("invalid station radius")?,
                                    )),
                                });
                            }
                            new::FilletSize::Variable(new::Stations {
                                points,
                                law: None,
                                chain_start: None,
                            })
                        }),
                        profile: None,
                        weight: None,
                    },
                    spine: None,
                    hold: [None, None],
                })
            })
            .collect::<Projected<_>>()?,
        controls: controls(),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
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
    // A named reference fixes the side, so the stored direction swap is
    // stated only for the default side.
    let flip = reference.is_none().then_some(Dimension::Literal(flip));
    Ok(FeatureOperation::Chamfer(Box::new(new::Chamfer {
        sets: vec![new::ChamferSet {
            edges: selections::set(selections::edges(edges)?)?,
            size,
            reference,
            flip,
            measure: None,
        }],
        controls: controls(),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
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
        bodies: None,
        removed: selections::faces(removed)?,
        thickness: Some(shell_wall(thickness, direction)),
        faces: overrides
            .iter()
            .map(|(faces, value, _)| {
                Ok(new::FaceThickness {
                    faces: selections::faces(faces)?,
                    thickness: Some(Dimension::Literal(*value)),
                })
            })
            .collect::<Projected<_>>()?,
        join: None,
        face_meeting: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    })))
}

pub(super) fn thicken(
    faces: &FaceRead,
    thickness: PositiveLength,
    controls: Option<(u16, u16)>,
) -> Projected<FeatureOperation> {
    Ok(FeatureOperation::Thicken(Box::new(new::Thicken {
        faces: selections::faces(faces)?,
        thickness: Some(match controls.map(|c| c.0) {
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
        boolean: Some(if controls.is_some_and(|c| c.1 == 1) {
            cadmpeg_ir::design::options::Boolean::NewBody
        } else {
            cadmpeg_ir::design::options::Boolean::Apply {
                op: if controls.is_some_and(|c| c.1 == 2) {
                    cadmpeg_ir::design::options::BooleanOp::Cut
                } else {
                    cadmpeg_ir::design::options::BooleanOp::Join
                },
                targets: Some(cadmpeg_ir::design::options::Targets::unread(
                    cadmpeg_ir::design::selection::Anchor::Input,
                )),
            }
        }),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    })))
}

pub(super) fn offset(
    faces: &FaceRead,
    distance: Length,
    unread_controls: bool,
) -> Projected<FeatureOperation> {
    Ok(FeatureOperation::Offset(Box::new(new::Offset {
        sets: vec![new::OffsetSet {
            faces: selections::faces(faces)?,
            distance: Some(Dimension::Literal(distance)),
        }],
        result: if unread_controls {
            new::OffsetResult::Copy(SheetOutput {
                solid: Some(Solidify::Sheet),
                boolean: Some(Boolean::NewBody),
            })
        } else {
            new::OffsetResult::Move {}
        },
        join: None,
        face_meeting: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    })))
}

pub(super) fn move_faces(
    faces: &FaceRead,
    direction: UnitVector3,
    distance: Length,
) -> Projected<FeatureOperation> {
    Ok(FeatureOperation::MoveFaces(Box::new(body_ops::MoveFaces {
        faces: selections::faces(faces)?,
        transformation: body_ops::Transformation {
            steps: vec![body_ops::TransformStep::Translate {
                direction: swept::direction(NonzeroVector3::from(direction))?,
                distance: Some(Dimension::Literal(distance)),
            }],
            resolved: None,
        },
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    })))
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
        positions: new::HolePositions::Placed(hole.points.iter().map(center).collect()),
        start: None,
        direction: Some(swept::direction(NonzeroVector3::from(hole.direction))?),
        shape: new::HoleShape::Bore(bore(&hole.head, hole.diameter)),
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
        standard: None,
        thread: hole.thread.as_ref().map(|fields| new::ThreadSpec {
            standard: fields.standard.as_ref().map(|standard| new::StandardSize {
                standard: standard.clone(),
                kind: None,
                size: fields.designation.clone().map(Dimension::Literal),
                class: fields.class.clone(),
            }),
            major_diameter: None,
            minor_diameter: fields.minor_diameter.map(Dimension::Literal),
            pitch_diameter: None,
            pitch: fields.pitch.map(Dimension::Literal),
            hand: None,
            length: None,
            modeled: None,
        }),
        targets: Some(cadmpeg_ir::design::options::Targets::unread(
            cadmpeg_ir::design::selection::Anchor::Input,
        )),
        series: Vec::new(),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    })))
}

fn bore(head: &HoleHead, diameter: PositiveLength) -> new::Bore {
    let tip = |angle| new::HoleBottom::DrillPoint {
        angle: Some(Dimension::Literal(angle)),
        depth_to: None,
    };
    let (head, bottom) = match *head {
        HoleHead::Simple => (new::HoleHead::Plain, None),
        HoleHead::SimpleDrilled { tip: angle } => (new::HoleHead::Plain, Some(tip(angle))),
        HoleHead::Countersink { diameter, angle } => (
            new::HoleHead::Countersink(new::Cone {
                diameter: Some(Dimension::Literal(diameter)),
                depth: None,
                angle: Some(Dimension::Literal(angle)),
            }),
            None,
        ),
        HoleHead::Counterbore { diameter, depth } => (
            new::HoleHead::Counterbore {
                diameter: Some(Dimension::Literal(diameter)),
                depth: Some(Dimension::Literal(depth)),
            },
            None,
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
        taper: None,
        bottom,
        near_chamfer: None,
        neck_chamfer: None,
        far_chamfer: None,
    }
}

pub(super) fn thread(
    face: &FaceRead,
    diameter: Option<PositiveLength>,
    pitch: Option<PositiveLength>,
    standard: Option<&NonBlankString>,
    designation: Option<&NonBlankString>,
) -> Projected<FeatureOperation> {
    Ok(FeatureOperation::Thread(Box::new(new::Thread {
        face: selections::faces(face)?,
        start: None,
        spec: new::ThreadSpec {
            standard: standard.map(|standard| new::StandardSize {
                standard: standard.clone(),
                kind: None,
                size: designation.cloned().map(Dimension::Literal),
                class: None,
            }),
            major_diameter: diameter.map(Dimension::Literal),
            minor_diameter: None,
            pitch_diameter: None,
            pitch: pitch.map(Dimension::Literal),
            hand: None,
            length: None,
            modeled: None,
        },
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    })))
}

fn station_on_endpoint(
    point: FinitePoint3,
    edge: &crate::feature::edge_selection::geometry::EdgeGeometry,
) -> bool {
    const EPS_STATION_ENDPOINT_MM: f64 = 1.0e-5;
    [edge.start, edge.end]
        .iter()
        .any(|end| point.as_raw().distance(*end.as_raw()) <= EPS_STATION_ENDPOINT_MM)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_station_must_equal_a_picked_endpoint() {
        use crate::feature::edge_selection::geometry::EdgeGeometry;
        use cadmpeg_ir::math::{Point3, Vector3};
        let point = |x, y, z| FinitePoint3::new(Point3::new(x, y, z)).unwrap();
        let edge = EdgeGeometry {
            start: point(0.0, 0.0, 0.0),
            end: point(0.0, 0.0, 20.0),
            interior: point(0.0, 0.0, 10.0),
            tangent: UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        };
        assert!(station_on_endpoint(edge.start, &edge));
        assert!(station_on_endpoint(edge.end, &edge));
        assert!(!station_on_endpoint(point(1.0, 0.0, 20.0), &edge));
    }

    #[test]
    fn offset_surface_copy_and_legacy_move() {
        let distance = Length::new(4.0).unwrap();
        for (unread_controls, expected) in [
            (
                true,
                new::OffsetResult::Copy(SheetOutput {
                    solid: Some(Solidify::Sheet),
                    boolean: Some(Boolean::NewBody),
                }),
            ),
            (false, new::OffsetResult::Move {}),
        ] {
            let FeatureOperation::Offset(value) =
                offset(&FaceRead::Empty, distance, unread_controls).unwrap()
            else {
                panic!("expected Offset");
            };
            assert_eq!(value.result, expected);
            assert_eq!(value.sets.len(), 1);
            assert_eq!(value.sets[0].distance, Some(Dimension::Literal(distance)));
        }
    }
}
