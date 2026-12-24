// SPDX-License-Identifier: Apache-2.0
//! Curves stated from the records their properties stored.

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use cadmpeg_ir::design::construction::{
    AnyConstruction, CurveValue, InputRole, PlaneValue, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::ops::shared::RadialDimension;
use cadmpeg_ir::design::ops::surface::{CurveDefinition, CurveFeature};
use cadmpeg_ir::design::ops::swept::{
    Helix, HelixLaw, HelixShape, HelixStart, HelixTaper, SpiralLaw,
};
use cadmpeg_ir::design::options::{Hand, NativeOptions, ProjectionDirection};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{FiniteReal, NonZeroLength, PositiveLength};

use crate::design::curve::{
    ReadCurve, ReadHelix, ReadProjection, ReadProjectionMode, ReadRise, ReadSection,
};

use super::{
    datum, kinds, sloped, unresolved, Angle, Construction, ConstructionInput, Dimension,
    FeatureOperation, FinitePoint3, FrameValue, InputReference, Length, LossNote, NativeOption,
    OperationFamily, Stating, UnitVector3,
};

const FULL_TURN_TOLERANCE: f64 = 1e-9;

/// The design curve of `read`, and whether a stored operand is not in it. A
/// curve that no definition holds has its operands as options.
pub(super) fn state(
    read: &ReadCurve,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let definition = match read {
        ReadCurve::Ellipse { radii, angles } => {
            let radius = |name: &str, radius: PositiveLength| {
                let radius = Length::from(radius);
                NativeOption::Length(stating.dimension(name, radius, radius.get()))
            };
            let angle = |name: &str, angle: Angle| {
                NativeOption::Angle(stating.dimension(name, angle, angle.get()))
            };
            let options = NativeOptions::from([
                (
                    cadmpeg_ir::codec_name!("fcstd:MajorRadius"),
                    radius("MajorRadius", radii[0]),
                ),
                (
                    cadmpeg_ir::codec_name!("fcstd:MinorRadius"),
                    radius("MinorRadius", radii[1]),
                ),
                (
                    cadmpeg_ir::codec_name!("fcstd:Angle1"),
                    angle("Angle1", angles[0]),
                ),
                (
                    cadmpeg_ir::codec_name!("fcstd:Angle2"),
                    angle("Angle2", angles[1]),
                ),
            ]);
            return (unresolved(OperationFamily::Curve, options), false);
        }
        ReadCurve::Polyline { points, closed } => {
            let points = points.iter().copied().map(NativeOption::Point).collect();
            let mut options = NativeOptions::from([(
                cadmpeg_ir::codec_name!("fcstd:Nodes"),
                NativeOption::List(points),
            )]);
            if let Some(closed) = closed {
                options.insert(
                    cadmpeg_ir::codec_name!("fcstd:Close"),
                    NativeOption::Bool(stating.flag("Close", *closed)),
                );
            }
            return (unresolved(OperationFamily::Curve, options), false);
        }
        ReadCurve::Vertex(position) => CurveDefinition::Point(point(
            stating,
            stating.frame(losses).as_ref(),
            *position,
            ["X", "Y", "Z"],
        )),
        ReadCurve::Line { start, end } => {
            let frame = stating.frame(losses);
            let ends = [
                point(stating, frame.as_ref(), *start, ["X1", "Y1", "Z1"]),
                point(stating, frame.as_ref(), *end, ["X2", "Y2", "Z2"]),
            ];
            let resolved = ends[0].resolved.zip(ends[1].resolved);
            let inputs = ends.map(|end| {
                let end = InputReference::Built(Box::new(AnyConstruction::Point(end)));
                input(Subject::Whole, Relation::Limit, Some(end), None)
            });
            CurveDefinition::Constructed(Construction {
                inputs: inputs.into(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: resolved.map(|(start, end)| CurveValue::Segment { start, end }),
                resolved_in: BTreeMap::new(),
            })
        }
        ReadCurve::Circle {
            radius,
            angles,
            names,
        } => CurveDefinition::Constructed(circle(stating, *radius, *angles, *names, losses)),
        ReadCurve::RegularPolygon {
            sides,
            circumradius,
        } => CurveDefinition::Polygon {
            placement: stating.frame(losses).unwrap_or_else(identity),
            sides: Some(stating.dimension("Polygon", *sides, f64::from(*sides))),
            circumradius: Some(stating.dimension(
                "Circumradius",
                *circumradius,
                circumradius.get(),
            )),
        },
    };
    (curve(definition, NativeOptions::new()), false)
}

/// The arc about the z axis of the object's frame. A whole turn is a circle.
fn circle(
    stating: &Stating<'_>,
    radius: PositiveLength,
    angles: [Angle; 2],
    names: [&'static str; 2],
    losses: &mut Vec<LossNote>,
) -> Construction<kinds::Curve> {
    let frame = stating.frame(losses).unwrap_or_else(identity);
    let placement = stating.placement();
    let resolved = placement.and_then(|placement| {
        let center = placement.apply_point(FinitePoint3::ZERO.get())?;
        let normal = placement.apply_normal(Vector3::new(0.0, 0.0, 1.0))?;
        let end = |angle: Angle| {
            let (sin, cos) = angle.get().sin_cos();
            placement.apply_point(cadmpeg_ir::math::Point3::new(
                radius.get() * cos,
                radius.get() * sin,
                0.0,
            ))
        };
        let turn = (angles[1].get() - angles[0].get()).rem_euclid(TAU);
        if turn <= FULL_TURN_TOLERANCE || TAU - turn <= FULL_TURN_TOLERANCE {
            return Some(CurveValue::Circle {
                center,
                normal,
                radius,
            });
        }
        Some(CurveValue::Arc {
            center,
            normal,
            radius,
            start: end(angles[0])?,
            end: end(angles[1])?,
        })
    });
    let plane = placement.and_then(|placement| {
        Some(PlaneValue {
            origin: placement.apply_point(FinitePoint3::ZERO.get())?,
            normal: placement.apply_normal(Vector3::new(0.0, 0.0, 1.0))?,
            x_axis: placement.apply_normal(Vector3::new(1.0, 0.0, 0.0))?,
        })
    });
    let built = |built| Some(InputReference::Built(Box::new(built)));
    let center = datum::of_kind::<kinds::Point>(
        frame.clone(),
        plane.as_ref().map(|plane| plane.origin),
        stating,
    );
    let plane = datum::of_kind::<kinds::Plane>(frame, plane, stating);
    let limit = |name: &str, angle: Angle| {
        let angle = ScalarDimension::Angle(stating.dimension(name, angle, angle.get()));
        input(Subject::Whole, Relation::Limit, None, Some(angle))
    };
    let length = Length::from(radius);
    let length = ScalarDimension::Length(stating.dimension("Radius", length, length.get()));
    Construction {
        inputs: vec![
            input(
                Subject::Whole,
                Relation::Coincident,
                built(AnyConstruction::Plane(plane)),
                None,
            ),
            input(
                Subject::Origin,
                Relation::Coincident,
                built(AnyConstruction::Point(center)),
                None,
            ),
            input(Subject::Whole, Relation::Radius, None, Some(length)),
            limit(names[0], angles[0]),
            limit(names[1], angles[1]),
        ],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved,
        resolved_in: BTreeMap::new(),
    }
}

/// The point at `position` in `frame`, whose coordinates are the properties
/// `names`.
fn point(
    stating: &Stating<'_>,
    frame: Option<&Construction<kinds::Frame>>,
    position: FinitePoint3,
    names: [&str; 3],
) -> Construction<kinds::Point> {
    let local = position.get();
    let coordinate = |name: &str, value: f64| {
        let length = Length::from_assigned_real(FiniteReal::new(value).unwrap_or(FiniteReal::ZERO));
        stating.dimension(name, length, value)
    };
    Construction {
        inputs: vec![input(
            Subject::Whole,
            Relation::Coordinates,
            frame.map(|frame| {
                InputReference::Built(Box::new(AnyConstruction::Frame(frame.clone())))
            }),
            Some(ScalarDimension::Position {
                x: coordinate(names[0], local.x),
                y: coordinate(names[1], local.y),
                z: coordinate(names[2], local.z),
            }),
        )],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: stating
            .placement()
            .and_then(|placement| placement.apply_point(local)),
        resolved_in: BTreeMap::new(),
    }
}

fn input(
    subject: Subject,
    relation: Relation,
    reference: Option<InputReference>,
    value: Option<ScalarDimension>,
) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole { subject, relation }),
        reference,
        value,
        reversed: None,
    }
}

fn identity() -> Construction<kinds::Frame> {
    let axis = |x, y, z| UnitVector3::new(Vector3::new(x, y, z));
    let axes = axis(1.0, 0.0, 0.0)
        .zip(axis(0.0, 1.0, 0.0))
        .zip(axis(0.0, 0.0, 1.0));
    Construction {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: axes.map(|((x_axis, y_axis), z_axis)| FrameValue {
            origin: FinitePoint3::ZERO,
            x_axis,
            y_axis,
            z_axis,
        }),
        resolved_in: BTreeMap::new(),
    }
}

fn curve(definition: CurveDefinition, native_options: NativeOptions) -> FeatureOperation {
    FeatureOperation::Curve(Box::new(CurveFeature {
        definition,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// The design helix of `read`, and whether a stored operand is not in it.
pub(super) fn helix(
    read: &ReadHelix,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let length =
        |name: &str, value: PositiveLength| Some(stating.dimension(name, value, value.get()));
    let mut native_options = NativeOptions::new();
    let mut unstated = false;
    let (shape, hand) = match read.rise {
        ReadRise::Helix {
            pitch,
            height,
            angle,
            left_handed,
            corrected,
        } => {
            if let Some(corrected) = corrected {
                native_options.insert(
                    cadmpeg_ir::codec_name!("fcstd:Style"),
                    NativeOption::Integer(Dimension::Literal(i64::from(corrected))),
                );
            }
            let shape = HelixShape::Helix {
                law: Some(HelixLaw::PitchHeight {
                    pitch: length("Pitch", pitch),
                    height: length("Height", height),
                }),
                taper: angle.and_then(|angle| {
                    sloped(stating, "Angle", angle, angle.get(), HelixTaper::Angle)
                }),
            };
            (shape, if left_handed { Hand::Left } else { Hand::Right })
        }
        ReadRise::Spiral { growth, turns } => {
            let pitch = NonZeroLength::new(growth.get())
                .map(|pitch| stating.dimension("Growth", pitch, pitch.get()));
            if pitch.is_none() {
                stating.note(&["helix law"], losses);
                unstated = true;
            }
            let shape = HelixShape::Spiral {
                law: Some(SpiralLaw::PitchTurns {
                    pitch,
                    turns: Some(stating.dimension("Rotations", turns, turns.get())),
                }),
            };
            (shape, Hand::Right)
        }
    };
    if let Some(segment) = read.segment {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:SegmentLength"),
            NativeOption::Real(stating.dimension(
                "SegmentLength",
                FiniteReal::from(segment),
                segment.get(),
            )),
        );
    }
    let definition = CurveDefinition::Helix(Helix {
        placement: stating.frame(losses).unwrap_or_else(identity),
        start: Some(HelixStart::Radius {
            radius: Some(RadialDimension::Radius(stating.dimension(
                "Radius",
                read.radius,
                read.radius.get(),
            ))),
            angle: Some(Dimension::Literal(Angle::ZERO)),
        }),
        shape,
        hand: Some(Dimension::Literal(hand)),
    });
    (curve(definition, native_options), unstated)
}

/// The design intersection of the two shapes of `read`, and whether a stored
/// operand is not in it.
pub(super) fn section(
    read: &ReadSection,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    let mut operand = |selection, name| {
        let picks = stating.picks(selection);
        if picks.is_none() {
            dropped.push(name);
        }
        stating.selection(picks, selection)
    };
    let definition = CurveDefinition::Intersection {
        first: operand(&read.base, "section base"),
        second: operand(&read.tool, "section tool"),
    };
    stating.note(&dropped, losses);
    let mut native_options = NativeOptions::new();
    if let Some(approximate) = read.approximate {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:Approximation"),
            NativeOption::Bool(stating.flag("Approximation", approximate)),
        );
    }
    (curve(definition, native_options), false)
}

/// The design projection of `read`, and whether a stored operand is not in it.
pub(super) fn projection(
    read: &ReadProjection,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    let mut dropped = Vec::new();
    let mut operand = |selection, name| {
        let picks = stating.picks(selection);
        if picks.is_none() {
            dropped.push(name);
        }
        stating.selection(picks, selection)
    };
    let definition = CurveDefinition::Projection {
        source: operand(&read.sources, "projection sources"),
        onto: operand(&read.support, "projection support"),
        direction: Some(ProjectionDirection::Along(Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(read.direction),
            resolved_in: BTreeMap::new(),
        })),
    };
    stating.note(&dropped, losses);
    let length = |name: &str, length: Length| {
        NativeOption::Length(stating.dimension(name, length, length.get()))
    };
    let mut native_options = NativeOptions::new();
    if let Some(mode) = read.mode {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:Mode"),
            NativeOption::Integer(Dimension::Literal(match mode {
                ReadProjectionMode::All => 0,
                ReadProjectionMode::Faces => 1,
                ReadProjectionMode::Edges => 2,
            })),
        );
    }
    if let Some(height) = read.height {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:Height"),
            length("Height", height.into()),
        );
    }
    if let Some(offset) = read.offset {
        native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:Offset"),
            length("Offset", offset),
        );
    }
    (curve(definition, native_options), false)
}
