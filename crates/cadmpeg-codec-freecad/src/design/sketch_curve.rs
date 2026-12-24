// SPDX-License-Identifier: Apache-2.0
//! A sketch curve as the geometry element stores it.
//!
//! Angles stay the numbers the element stores. [`SketchCurve::planar`] is the
//! planar curve.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

/// A geometric locus on a sketch entity.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum SketchLocus {
    /// The complete entity.
    Entity(SketchEntityId),
    /// Stored start point of a bounded entity.
    Start(SketchEntityId),
    /// Stored end point of a bounded entity.
    End(SketchEntityId),
    /// Center of a circle, arc, ellipse, or hyperbola, or vertex of a parabola.
    Center(SketchEntityId),
}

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
        /// The element stores the smaller radius as its major radius.
        turned: bool,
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
            ..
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
    cadmpeg_core::nonblank_literal!("fcstd").qualify(name)
}

/// One geometry element as read.
#[derive(Debug)]
pub(crate) struct ReadEntity {
    pub(super) id: SketchEntityId,
    pub(super) geometry: ReadGeometry,
    pub(super) construction: bool,
    pub(super) native_ref: Option<String>,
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
        }
    }

    /// The element's class, named `fcstd:<class>`.
    pub(super) fn kind(&self) -> NonBlankString {
        match &self.geometry {
            ReadGeometry::Curve(curve) => stated_kind(curve),
            ReadGeometry::External => codec_kind("external_reference"),
        }
    }
}

/// A parsed curve, or an external reference the geometry list does not store.
#[derive(Debug)]
pub(crate) enum ReadGeometry {
    Curve(SketchCurve),
    External,
}

impl ReadGeometry {
    pub(super) fn is_point(&self) -> bool {
        matches!(self, Self::Curve(SketchCurve::Point { .. }))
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

    /// Whether it is an ellipse that the element stores with the smaller
    /// radius first.
    pub(super) fn is_turned_ellipse(&self) -> bool {
        matches!(self, Self::Curve(SketchCurve::Ellipse { turned: true, .. }))
    }

    /// The index in the neutral knot vector of the knot `stored`, where the
    /// element is a spline.
    ///
    /// An internal alignment counts the distinct knots that the element
    /// stores. The neutral vector repeats each knot by its multiplicity, and
    /// extends a periodic curve past both ends of its domain. The index is
    /// that of the first entry with the value of the knot. `None` where the
    /// spline stores no such knot.
    pub(super) fn knot_index(&self, stored: u32) -> Option<u32> {
        let Self::Curve(SketchCurve::Nurbs { curve }) = self else {
            return Some(stored);
        };
        let knots = curve.knots().as_slice();
        let held = if curve.periodic() {
            let start = *knots.get(usize::try_from(curve.degree()).ok()?)?;
            let end = *knots.get(curve.pole_rows().count())?;
            start..=end
        } else {
            *knots.first()?..=*knots.last()?
        };
        let index = knots
            .iter()
            .enumerate()
            .filter(|(index, knot)| {
                held.contains(*knot)
                    && index
                        .checked_sub(1)
                        .and_then(|before| knots.get(before))
                        .is_none_or(|before| *before < **knot)
            })
            .map(|(index, _)| index)
            .nth(usize::try_from(stored).ok()?)?;
        u32::try_from(index).ok()
    }

    /// The index `stored` of a pole, where the element is no spline or a
    /// spline that stores such a pole.
    ///
    /// The neutral curve repeats the first poles of a periodic spline at its
    /// end, as many as it has knots before the start of its domain. Those are
    /// no stored poles.
    pub(super) fn pole_index(&self, stored: u32) -> Option<u32> {
        let Self::Curve(SketchCurve::Nurbs { curve }) = self else {
            return Some(stored);
        };
        let repeated = if curve.periodic() {
            let knots = curve.knots().as_slice();
            let start = *knots.get(usize::try_from(curve.degree()).ok()?)?;
            knots.iter().take_while(|knot| **knot < start).count()
        } else {
            0
        };
        let poles = curve.pole_rows().count().checked_sub(repeated)?;
        (usize::try_from(stored).ok()? < poles).then_some(stored)
    }

    /// A center locus the neutral symmetry constraint accepts.
    pub(super) fn admits_center(&self) -> bool {
        matches!(
            self,
            Self::External
                | Self::Curve(
                    SketchCurve::Circle { .. }
                        | SketchCurve::Arc { .. }
                        | SketchCurve::Ellipse { .. }
                        | SketchCurve::Hyperbola { .. }
                        | SketchCurve::Parabola { .. }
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
