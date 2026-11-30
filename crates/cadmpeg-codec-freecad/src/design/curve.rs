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
    Angle, FiniteReal, Length, NonNegativeLength, PositiveLength, PositiveReal, SlopeAngle,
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
    /// An arc about the z axis from the first angle to the second.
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
        closed: bool,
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
                chain: FeaturePolyline::from_parts(points.clone(), *closed)?,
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
    Ok(Some(match kind {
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
            closed: super::bool_property(ctx, properties, "Close")?.unwrap_or(false),
        },
        "Part::RegularPolygon" => ReadCurve::RegularPolygon {
            sides: required!(u32::try_from(required!(super::integer_property(
                ctx, properties, "Polygon"
            )?))
            .ok()),
            circumradius: required!(radius("Circumradius")?),
        },
        _ => return Ok(None),
    }))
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
        /// `Style` is 1.
        corrected: bool,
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
    /// The turns of each segment. `None` is one segment for the whole curve.
    pub(super) segment: Option<PositiveReal>,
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
                Some(if corrected {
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
        Some(FeatureOperation::Helix {
            axis_origin: FinitePoint3::ZERO,
            axis_direction: FeatureDirection3::Z_AXIS,
            radius: self.radius,
            shape,
            revolutions,
            start_angle: Angle::ZERO,
            clockwise,
            segment_turns: self.segment,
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
    let segment_default = if kind == "Part::Spiral" {
        DEFAULT_PART_SPIRAL_SEGMENT_TURNS
    } else {
        0.0
    };
    let segment = required!(super::finite_float_selector(
        ctx,
        properties,
        "SegmentLength",
        "App::PropertyQuantityConstraint",
        required!(FiniteReal::new(segment_default)),
    )?);
    if segment.get() < 0.0 {
        return Ok(None);
    }
    let segment = PositiveReal::try_from(segment).ok();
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
            0 => false,
            1 => true,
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
    pub(super) approximate: bool,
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
            approximate: Some(self.approximate),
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
        approximate: super::bool_property(ctx, properties, "Approximation")?.unwrap_or(false),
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
    pub(super) mode: ReadProjectionMode,
    pub(super) height: NonNegativeLength,
    pub(super) offset: Length,
}

impl ReadProjection {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureOperation {
        FeatureOperation::ProjectOnSurface {
            sources: PathRef::Native(self.sources.property.clone()),
            support_face: FaceSelection::Native(self.support.property.clone()),
            direction: self.direction,
            mode: match self.mode {
                ReadProjectionMode::All => SurfaceProjectionMode::All,
                ReadProjectionMode::Faces => SurfaceProjectionMode::Faces,
                ReadProjectionMode::Edges => SurfaceProjectionMode::Edges,
            },
            height: self.height,
            offset: self.offset,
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
        0 => ReadProjectionMode::All,
        1 => ReadProjectionMode::Faces,
        2 => ReadProjectionMode::Edges,
        _ => return Ok(None),
    };
    let height = match super::property(properties, "Height") {
        Some(_) => required!(super::scalar_named(ctx, properties, "Height")?
            .and_then(NonNegativeLength::from_finite_assigned_real)),
        None => NonNegativeLength::ZERO,
    };
    let offset = match super::property(properties, "Offset") {
        Some(_) => {
            Length::from_assigned_real(required!(super::scalar_named(ctx, properties, "Offset")?))
        }
        None => Length::ZERO,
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
