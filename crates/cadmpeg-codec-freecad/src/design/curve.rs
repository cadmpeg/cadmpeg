// SPDX-License-Identifier: Apache-2.0
//! Curve objects as their properties store them.
//!
//! `arena` is the feature-arena copy. The design statement matches the record.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::geometry::{
    FeatureCircularArc, FeatureDirection3, FeatureEllipticArc, FeatureLineSegment, FeaturePolyline,
    FinitePoint3,
};
use cadmpeg_ir::features::parameters::PolygonSideCount;
use cadmpeg_ir::features::profiles::PathRef;
use cadmpeg_ir::features::selections::{BodySelection, FaceSelection};
use cadmpeg_ir::features::surface_inputs::SurfaceProjectionMode;
use cadmpeg_ir::features::sweeps::{HelixConstructionStyle, HelixShape};
use cadmpeg_ir::features::{FeatureOperation, SectionOperands};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{
    Angle, FiniteReal, Length, NonNegativeLength, NonNegativeReal, PositiveLength, PositiveReal,
    SlopeAngle,
};
use cadmpeg_ir::units::UnitVector3;

use super::operand::{Links, ReadSelection};
use super::PropertyRecord;
use crate::native::EntryRecord;

const DEFAULT_PART_SPIRAL_SEGMENT_TURNS: f64 = 1.0;

/// A curve object that links no other object, in its own frame.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ReadCurve {
    Vertex(FinitePoint3),
    /// The ends are distinct.
    Line {
        start: FinitePoint3,
        end: FinitePoint3,
    },
    /// An arc about the z axis from the first angle to the second, which
    /// differ.
    Circle {
        radius: PositiveLength,
        angles: [Angle; 2],
        /// The properties that store the angles.
        names: [&'static str; 2],
    },
    Ellipse {
        radii: [PositiveLength; 2],
        angles: [Angle; 2],
    },
    Polyline {
        points: Vec<FinitePoint3>,
        /// `Close`, where it is stored.
        closed: Option<bool>,
    },
    RegularPolygon {
        sides: u32,
        circumradius: PositiveLength,
    },
}

impl ReadCurve {
    /// The feature-arena copy. `None` where the arena refuses the geometry.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        let range = |angles: &[Angle; 2]| DirectedParameterRange::from_angle_endpoints(*angles);
        Some(match self {
            Self::Vertex(position) => FeatureOperation::PointGeometry {
                position: *position,
            },
            Self::Line { start, end } => FeatureOperation::LineSegment {
                segment: FeatureLineSegment::from_parts(*start, *end)?,
            },
            Self::Circle { radius, angles, .. } => FeatureOperation::CircularArc {
                arc: FeatureCircularArc::from_parts(
                    FinitePoint3::ZERO,
                    FeatureDirection3::Z_AXIS,
                    *radius,
                    range(angles).ok()?,
                ),
            },
            Self::Ellipse { radii, angles } => FeatureOperation::EllipticArc {
                arc: FeatureEllipticArc::new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    *radii,
                    range(angles).ok()?,
                )?,
            },
            Self::Polyline { points, closed } => FeatureOperation::Polyline {
                chain: FeaturePolyline::from_parts(points.clone(), closed.unwrap_or(false))?,
            },
            Self::RegularPolygon {
                sides,
                circumradius,
            } => FeatureOperation::RegularPolygonCurve {
                sides: PolygonSideCount::new(*sides)?,
                circumradius: *circumradius,
            },
        })
    }
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    entries: &[EntryRecord],
) -> Result<Option<ReadCurve>, CodecError> {
    let scalar = |name: &str| super::scalar_named(ctx, properties, name);
    let point = |names: [&str; 3]| -> Result<Option<FinitePoint3>, CodecError> {
        Ok(Some(FinitePoint3::from_coordinates(
            required!(scalar(names[0])?),
            required!(scalar(names[1])?),
            required!(scalar(names[2])?),
        )))
    };
    let angle = |name: &str| -> Result<Option<Angle>, CodecError> {
        Ok(scalar(name)?.and_then(|value| Angle::new(value.get().to_radians())))
    };
    let radius = |name: &str| -> Result<Option<PositiveLength>, CodecError> {
        Ok(scalar(name)?.and_then(PositiveLength::from_assigned_real))
    };
    let read = match kind {
        "Part::Vertex" => ReadCurve::Vertex(required!(point(["X", "Y", "Z"])?)),
        "Part::Line" => ReadCurve::Line {
            start: required!(point(["X1", "Y1", "Z1"])?),
            end: required!(point(["X2", "Y2", "Z2"])?),
        },
        "Part::Circle" => {
            let names = if super::property(properties, "Angle0").is_some() {
                ["Angle0", "Angle1"]
            } else {
                ["Angle1", "Angle2"]
            };
            ReadCurve::Circle {
                radius: required!(radius("Radius")?),
                angles: [required!(angle(names[0])?), required!(angle(names[1])?)],
                names,
            }
        }
        "Part::Ellipse" => ReadCurve::Ellipse {
            radii: [
                required!(radius("MajorRadius")?),
                required!(radius("MinorRadius")?),
            ],
            angles: [required!(angle("Angle1")?), required!(angle("Angle2")?)],
        },
        "Part::Polygon" => ReadCurve::Polyline {
            points: required!(super::vector_list_property(
                ctx, properties, "Nodes", entries
            )?),
            closed: super::bool_property(ctx, properties, "Close")?,
        },
        "Part::RegularPolygon" => ReadCurve::RegularPolygon {
            sides: required!(u32::try_from(required!(super::integer_property(
                ctx, properties, "Polygon"
            )?))
            .ok()),
            circumradius: required!(radius("Circumradius")?),
        },
        _ => return Ok(None),
    };
    let is_curve = match &read {
        ReadCurve::Line { start, end } => start != end,
        ReadCurve::Circle { angles, .. } => angles[0] != angles[1],
        ReadCurve::RegularPolygon { sides, .. } => *sides >= 3,
        ReadCurve::Vertex(_) | ReadCurve::Ellipse { .. } | ReadCurve::Polyline { .. } => true,
    };
    Ok(is_curve.then_some(read))
}

/// The rise of a helix object.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ReadRise {
    Helix {
        pitch: PositiveLength,
        height: PositiveLength,
        /// The cone angle, where it is stored.
        angle: Option<Angle>,
        left_handed: bool,
        /// `Style` is 1. `None` where it is not stored.
        corrected: Option<bool>,
    },
    Spiral {
        growth: NonNegativeLength,
        turns: PositiveReal,
    },
}

/// A `Part::Helix` or a `Part::Spiral`, about its frame's z axis.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadHelix {
    pub(super) radius: PositiveLength,
    pub(super) rise: ReadRise,
    /// The turns of each segment. Zero is one segment for the whole curve, and
    /// `None` where `SegmentLength` is not stored.
    pub(super) segment: Option<NonNegativeReal>,
}

impl ReadHelix {
    /// The feature-arena copy. `None` where the arena refuses a value.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        let (shape, revolutions, clockwise, construction_style) = match self.rise {
            ReadRise::Helix {
                pitch,
                height,
                angle,
                left_handed,
                corrected,
            } => (
                match angle.filter(|angle| angle.get() != 0.0) {
                    None => HelixShape::Cylindrical {
                        pitch: pitch.into(),
                    },
                    Some(angle) => HelixShape::Conical {
                        pitch: pitch.into(),
                        cone_angle: SlopeAngle::new(angle.get())?,
                    },
                },
                PositiveReal::new(height.get() / pitch.get())?,
                left_handed,
                Some(if corrected.unwrap_or(false) {
                    HelixConstructionStyle::Corrected
                } else {
                    HelixConstructionStyle::Legacy
                }),
            ),
            ReadRise::Spiral { growth, turns } => (
                HelixShape::Spiral {
                    radial_growth: growth.into(),
                },
                turns,
                false,
                None,
            ),
        };
        let segment = match (self.segment, self.rise) {
            (Some(stored), _) => stored.get(),
            (None, ReadRise::Spiral { .. }) => DEFAULT_PART_SPIRAL_SEGMENT_TURNS,
            (None, ReadRise::Helix { .. }) => 0.0,
        };
        Some(FeatureOperation::Helix {
            axis_origin: FinitePoint3::ZERO,
            axis_direction: FeatureDirection3::Z_AXIS,
            radius: self.radius,
            shape,
            revolutions,
            start_angle: Angle::ZERO,
            clockwise,
            segment_turns: PositiveReal::new(segment),
            construction_style,
        })
    }
}

pub(super) fn read_helix(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<ReadHelix>, CodecError> {
    let scalar = |name: &str| super::scalar_named(ctx, properties, name);
    let length = |name: &str| -> Result<Option<PositiveLength>, CodecError> {
        Ok(scalar(name)?.and_then(PositiveLength::from_assigned_real))
    };
    let radius = required!(length("Radius")?);
    let segment = match super::property(properties, "SegmentLength") {
        Some(_) => Some(required!(super::finite_float_selector(
            ctx,
            properties,
            "SegmentLength",
            "App::PropertyQuantityConstraint",
            FiniteReal::ZERO,
        )?
        .and_then(|turns| NonNegativeReal::new(turns.get())))),
        None => None,
    };
    let rise = if kind == "Part::Helix" {
        let pitch = required!(length("Pitch")?);
        let height = required!(length("Height")?);
        let degrees = scalar("Angle")?;
        if degrees.is_some_and(|degrees| degrees.get().abs() >= 90.0) {
            return Ok(None);
        }
        let angle = match degrees {
            Some(degrees) => Some(required!(Angle::new(degrees.get().to_radians()))),
            None => None,
        };
        let left_handed = match required!(super::enumeration_selector(
            ctx,
            properties,
            "LocalCoord",
            0
        )?) {
            0 => false,
            1 => true,
            _ => return Ok(None),
        };
        let corrected = match required!(super::enumeration_selector(ctx, properties, "Style", 0)?) {
            _ if super::property(properties, "Style").is_none() => None,
            0 => Some(false),
            1 => Some(true),
            _ => return Ok(None),
        };
        ReadRise::Helix {
            pitch,
            height,
            angle,
            left_handed,
            corrected,
        }
    } else {
        ReadRise::Spiral {
            growth: required!(NonNegativeLength::from_finite_assigned_real(required!(
                scalar("Growth")?
            ))),
            turns: required!(PositiveReal::from_finite(required!(scalar("Rotations")?))),
        }
    };
    Ok(Some(ReadHelix {
        radius,
        rise,
        segment,
    }))
}

/// A `Part::Section`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReadSection {
    pub(super) base: ReadSelection,
    pub(super) tool: ReadSelection,
    /// `None` where `Approximation` is not stored.
    pub(super) approximate: Option<bool>,
}

impl ReadSection {
    /// The feature-arena copy. `None` where the arena refuses the operands.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::SectionShape {
            operands: SectionOperands::new(
                BodySelection::Native(self.base.property.clone()),
                BodySelection::Native(self.tool.property.clone()),
            )
            .ok()?,
            approximate: Some(self.approximate.unwrap_or(false)),
        })
    }
}

pub(super) fn read_section(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadSection>, CodecError> {
    let operand = |name: &str| {
        super::property(properties, name)
            .filter(|property| property.links().len() == 1)
            .map(|property| links.selection(property))
    };
    Ok(Some(ReadSection {
        base: required!(operand("Base")),
        tool: required!(operand("Tool")),
        approximate: super::bool_property(ctx, properties, "Approximation")?,
    }))
}

/// What a projection on a surface makes of the projected curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadProjectionMode {
    All,
    Faces,
    Edges,
}

/// A `Part::ProjectOnSurface`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadProjection {
    pub(super) sources: ReadSelection,
    pub(super) support: ReadSelection,
    pub(super) direction: UnitVector3,
    pub(super) mode: Option<ReadProjectionMode>,
    pub(super) height: Option<NonNegativeLength>,
    pub(super) offset: Option<Length>,
}

impl ReadProjection {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureOperation {
        FeatureOperation::ProjectOnSurface {
            sources: PathRef::Native(self.sources.property.clone()),
            support_face: FaceSelection::Native(self.support.property.clone()),
            direction: self.direction,
            mode: match self.mode.unwrap_or(ReadProjectionMode::All) {
                ReadProjectionMode::All => SurfaceProjectionMode::All,
                ReadProjectionMode::Faces => SurfaceProjectionMode::Faces,
                ReadProjectionMode::Edges => SurfaceProjectionMode::Edges,
            },
            height: self.height.unwrap_or(NonNegativeLength::ZERO),
            offset: self.offset.unwrap_or(Length::ZERO),
        }
    }
}

pub(super) fn read_projection(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadProjection>, CodecError> {
    let sources = required!(super::property(properties, "Projection"));
    if sources.links().is_empty() {
        return Ok(None);
    }
    let support = required!(super::property(properties, "SupportFace"));
    if support.links().len() != 1 {
        return Ok(None);
    }
    let mode = match required!(super::enumeration_selector(ctx, properties, "Mode", 0)?) {
        _ if super::property(properties, "Mode").is_none() => None,
        0 => Some(ReadProjectionMode::All),
        1 => Some(ReadProjectionMode::Faces),
        2 => Some(ReadProjectionMode::Edges),
        _ => return Ok(None),
    };
    let height = match super::property(properties, "Height") {
        Some(_) => Some(required!(super::scalar_named(ctx, properties, "Height")?
            .and_then(NonNegativeLength::from_finite_assigned_real))),
        None => None,
    };
    let offset = match super::property(properties, "Offset") {
        Some(_) => Some(Length::from_assigned_real(required!(super::scalar_named(
            ctx, properties, "Offset"
        )?))),
        None => None,
    };
    let direction = required!(super::vector_property(ctx, properties, "Direction")?
        .and_then(|value| UnitVector3::normalized(value.get())));
    Ok(Some(ReadProjection {
        sources: links.selection(sources),
        support: links.selection(support),
        direction,
        mode,
        height,
        offset,
    }))
}
