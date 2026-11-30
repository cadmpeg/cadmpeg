// SPDX-License-Identifier: Apache-2.0
//! A sketch curve as the geometry element stores it.
//!
//! Angles stay the numbers the element stores. [`SketchCurve::planar`] is the
//! planar curve, and [`SketchCurve::arena`] is the sketch-arena copy.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveLength};
use cadmpeg_ir::sketches::{
    SketchEntity, SketchEntityId, SketchGeometry, SketchGeometryDefinition, SketchId, SketchLocus,
};
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

/// The geometry of one sketch element, or the class name where the element
/// stores none the decoder reads.
#[derive(Debug, Clone)]
pub(super) enum SketchCurve {
    Point {
        position: Point2,
    },
    Line {
        start: Point2,
        end: Point2,
    },
    ReferenceLine {
        origin: Point2,
        direction: Point2,
    },
    Circle {
        center: Point2,
        radius: Length,
    },
    Arc {
        center: FinitePoint2,
        radius: PositiveLength,
        start_angle: Angle,
        end_angle: Angle,
    },
    Ellipse {
        center: Point2,
        major_angle: Angle,
        major_radius: Length,
        minor_radius: Length,
        bounds: Option<[Angle; 2]>,
    },
    Hyperbola {
        center: Point2,
        major_angle: Angle,
        major_radius: Length,
        minor_radius: Length,
        bounds: Option<[f64; 2]>,
    },
    Parabola {
        vertex: Point2,
        axis_angle: Angle,
        focal_length: Length,
        bounds: Option<[f64; 2]>,
    },
    Nurbs {
        curve: PcurveNurbs,
    },
    /// The element's class, where it stores no curve the decoder reads.
    Native {
        native_kind: NonBlankString,
    },
}

impl SketchCurve {
    /// The planar curve, where the stored numbers admit one.
    pub(super) fn planar(&self) -> Option<PlanarCurve> {
        stated_curve(self)
    }

    /// The sketch-arena copy.
    pub(super) fn arena(&self) -> Result<SketchGeometry, CodecError> {
        use SketchGeometryDefinition as Definition;
        let geometry = match self {
            Self::Point { position } => Definition::Point {
                position: *position,
            },
            Self::Line { start, end } => Definition::Line {
                start: *start,
                end: *end,
            },
            Self::ReferenceLine { origin, direction } => Definition::ReferenceLine {
                origin: *origin,
                direction: *direction,
            },
            Self::Circle { center, radius } => Definition::Circle {
                center: *center,
                radius: *radius,
            },
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
            } => {
                return SketchGeometry::from_parts(Definition::Arc {
                    center: *center,
                    radius: *radius,
                    start_angle: *start_angle,
                    end_angle: *end_angle,
                })
                .map_err(CodecError::malformed);
            }
            Self::Ellipse {
                center,
                major_angle,
                major_radius,
                minor_radius,
                bounds,
            } => Definition::Ellipse {
                center: *center,
                major_angle: *major_angle,
                radii: cadmpeg_ir::sketches::EllipseRadii {
                    major_radius: *major_radius,
                    minor_radius: *minor_radius,
                },
                bounds: *bounds,
            },
            Self::Hyperbola {
                center,
                major_angle,
                major_radius,
                minor_radius,
                bounds,
            } => Definition::Hyperbola {
                center: *center,
                major_angle: *major_angle,
                major_radius: *major_radius,
                minor_radius: *minor_radius,
                bounds: *bounds,
            },
            Self::Parabola {
                vertex,
                axis_angle,
                focal_length,
                bounds,
            } => Definition::Parabola {
                vertex: *vertex,
                axis_angle: *axis_angle,
                focal_length: *focal_length,
                bounds: *bounds,
            },
            Self::Nurbs { curve } => Definition::Nurbs {
                curve: curve.clone(),
            },
            Self::Native { native_kind } => Definition::Native {
                native_kind: native_kind.clone(),
            },
        };
        SketchGeometry::try_from(geometry).map_err(CodecError::malformed)
    }
}

/// The planar curve of `curve`, where it is a point, a line, a circle, an
/// arc, a conic, or a NURBS curve whose directions have a length.
pub(super) fn stated_curve(curve: &SketchCurve) -> Option<PlanarCurve> {
    let point = |position: Point2| FinitePoint2::new(position);
    let positive = |length: Length| PositiveLength::new(length.get());
    Some(match curve {
        SketchCurve::Point { position } => PlanarCurve::Point(point(*position)?),
        SketchCurve::Line { start, end } => PlanarCurve::Line {
            start: point(*start)?,
            end: point(*end)?,
        },
        SketchCurve::ReferenceLine { origin, direction } => {
            let [u, v] = [direction.u, direction.v];
            let length = u.portable_hypot(v);
            PlanarCurve::InfiniteLine {
                through: point(*origin)?,
                direction: UnitVector2::new([u / length, v / length])?,
            }
        }
        SketchCurve::Circle { center, radius } => PlanarCurve::Circle {
            center: point(*center)?,
            radius: positive(*radius)?,
        },
        SketchCurve::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => PlanarCurve::Arc {
            center: *center,
            radius: *radius,
            start: *start_angle,
            end: *end_angle,
        },
        SketchCurve::Ellipse {
            center,
            major_angle,
            major_radius,
            minor_radius,
            bounds,
        } => {
            let (sin, cos) = major_angle.get().portable_sin_cos();
            PlanarCurve::Ellipse {
                center: point(*center)?,
                major: UnitVector2::new([cos, sin])?,
                radii: [positive(*major_radius)?, positive(*minor_radius)?],
                range: *bounds,
            }
        }
        SketchCurve::Hyperbola {
            center,
            major_angle,
            major_radius,
            minor_radius,
            bounds,
        } => {
            let (sin, cos) = major_angle.get().portable_sin_cos();
            PlanarCurve::Hyperbola {
                center: point(*center)?,
                major: UnitVector2::new([cos, sin])?,
                radii: [positive(*major_radius)?, positive(*minor_radius)?],
                range: match bounds {
                    Some([start, end]) => Some([FiniteReal::new(*start)?, FiniteReal::new(*end)?]),
                    None => None,
                },
            }
        }
        SketchCurve::Parabola {
            vertex,
            axis_angle,
            focal_length,
            bounds,
        } => {
            let (sin, cos) = axis_angle.get().portable_sin_cos();
            PlanarCurve::Parabola {
                vertex: point(*vertex)?,
                axis: UnitVector2::new([cos, sin])?,
                focal: positive(*focal_length)?,
                range: match bounds {
                    Some([start, end]) => Some([FiniteReal::new(*start)?, FiniteReal::new(*end)?]),
                    None => None,
                },
            }
        }
        SketchCurve::Nurbs { curve } => PlanarCurve::Nurbs(curve.clone()),
        SketchCurve::Native { .. } => return None,
    })
}

/// The kind of an element, named `fcstd:<class>`.
pub(super) fn stated_kind(curve: &SketchCurve) -> NonBlankString {
    let name = match curve {
        SketchCurve::Native { native_kind } => native_kind.as_str(),
        SketchCurve::Point { .. } => "point",
        SketchCurve::Line { .. } => "line",
        SketchCurve::ReferenceLine { .. } => "reference_line",
        SketchCurve::Circle { .. } => "circle",
        SketchCurve::Arc { .. } => "arc",
        SketchCurve::Ellipse { .. } => "ellipse",
        SketchCurve::Hyperbola { .. } => "hyperbola",
        SketchCurve::Parabola { .. } => "parabola",
        SketchCurve::Nurbs { .. } => "nurbs",
    };
    codec_kind(name)
}

/// A class name prefixed `fcstd:`, left unchanged when it already is.
pub(super) fn codec_kind(name: &str) -> NonBlankString {
    let codec = cadmpeg_core::nonblank_literal!("fcstd");
    match name
        .strip_prefix(codec.as_str())
        .filter(|tail| tail.starts_with(':'))
    {
        Some(tail) => codec.with_suffix(tail),
        None => codec.with_suffix(&format!(":{name}")),
    }
}

/// One geometry element as read.
#[derive(Debug)]
pub(crate) struct ReadEntity {
    pub(super) id: SketchEntityId,
    pub(super) geometry: ReadGeometry,
    pub(super) construction: bool,
    pub(super) native_ref: Option<String>,
    pub(super) geometry_ref: Option<String>,
    pub(super) endpoint_refs: Vec<String>,
    /// The planar curve, where the stored numbers admit one.
    pub(super) planar: Option<PlanarCurve>,
}

impl ReadEntity {
    pub(super) fn curve(
        id: SketchEntityId,
        curve: SketchCurve,
        construction: bool,
        native_ref: Option<String>,
    ) -> Self {
        Self {
            id,
            planar: curve.planar(),
            geometry: ReadGeometry::Curve(curve),
            construction,
            native_ref,
            geometry_ref: None,
            endpoint_refs: Vec::new(),
        }
    }

    /// The element's class, named `fcstd:<class>`.
    pub(super) fn kind(&self) -> NonBlankString {
        match &self.geometry {
            ReadGeometry::Curve(curve) => stated_kind(curve),
            ReadGeometry::External { .. } => codec_kind("external_reference"),
        }
    }

    /// The sketch-arena copy of this element.
    pub(super) fn arena(&self, sketch: &SketchId) -> Result<SketchEntity, CodecError> {
        let geometry = self.geometry.arena()?;
        Ok(SketchEntity::new(self.id.clone(), sketch.clone(), geometry)
            .with_construction(self.construction)
            .with_native_ref(self.native_ref.clone())
            .with_geometry_ref(self.geometry_ref.clone())
            .with_endpoint_refs(self.endpoint_refs.clone()))
    }
}

/// A parsed curve, or an external reference the geometry list does not store.
#[derive(Debug)]
pub(crate) enum ReadGeometry {
    Curve(SketchCurve),
    External {
        document: Option<String>,
        object: NonBlankString,
        subelements: Vec<String>,
    },
}

impl ReadGeometry {
    fn arena(&self) -> Result<SketchGeometry, CodecError> {
        match self {
            Self::Curve(curve) => curve.arena(),
            Self::External {
                document,
                object,
                subelements,
            } => SketchGeometry::try_from(SketchGeometryDefinition::ExternalReference {
                document: document.clone(),
                object: object.clone(),
                subelements: subelements.clone(),
            })
            .map_err(CodecError::malformed),
        }
    }

    pub(super) fn is_point(&self) -> bool {
        matches!(self, Self::Curve(SketchCurve::Point { .. }))
    }

    pub(super) fn is_line(&self) -> bool {
        matches!(self, Self::Curve(SketchCurve::Line { .. }))
    }

    pub(super) fn is_linear(&self) -> bool {
        matches!(
            self,
            Self::Curve(SketchCurve::Line { .. } | SketchCurve::ReferenceLine { .. })
        )
    }

    pub(super) fn is_circle(&self) -> bool {
        matches!(self, Self::Curve(SketchCurve::Circle { .. }))
    }

    /// A center locus the neutral symmetry constraint accepts.
    pub(super) fn admits_center(&self) -> bool {
        matches!(
            self,
            Self::External { .. }
                | Self::Curve(
                    SketchCurve::Circle { .. }
                        | SketchCurve::Arc { .. }
                        | SketchCurve::Ellipse { .. }
                        | SketchCurve::Native { .. }
                )
        )
    }

    pub(super) fn locus(&self, id: SketchEntityId, position: i64) -> Option<SketchLocus> {
        if !matches!(position, 0..=3) {
            return None;
        }
        if self.is_point() {
            return Some(SketchLocus::Entity(id));
        }
        Some(match position {
            0 => SketchLocus::Entity(id),
            1 => SketchLocus::Start(id),
            2 => SketchLocus::End(id),
            3 => SketchLocus::Center(id),
            _ => return None,
        })
    }
}
