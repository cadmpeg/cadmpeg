// SPDX-License-Identifier: Apache-2.0
//! The kind of shape a sketch entity is, as far as the rules read it.

use crate::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, PlanarCurve, SketchSpace, Spatial, SpatialCurve,
};
use crate::geometry::InlineCurve;

/// The shape of an entity's curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Point,
    Line,
    InfiniteLine,
    Circle,
    Arc,
    /// An ellipse, with whether it is bounded.
    Ellipse(bool),
    Parabola(bool),
    Hyperbola(bool),
    /// A NURBS curve, with whether it is rational, and its pole and knot
    /// counts.
    Nurbs {
        rational: bool,
        poles: usize,
        knots: usize,
    },
    /// A non-planar curve in a planar sketch, with whether it may be straight.
    Spatial {
        straight: bool,
    },
    Other,
}

impl Shape {
    pub(super) const fn bounded(self) -> bool {
        matches!(
            self,
            Self::Line
                | Self::Arc
                | Self::Ellipse(true)
                | Self::Parabola(true)
                | Self::Hyperbola(true)
                | Self::Nurbs { .. }
                | Self::Spatial { .. }
                | Self::Other
        )
    }

    pub(super) const fn circular(self) -> bool {
        matches!(self, Self::Circle | Self::Arc)
    }

    /// Whether the curve may run along one line: it is no point and no conic.
    pub(super) const fn may_be_straight(self) -> bool {
        matches!(
            self,
            Self::Line
                | Self::InfiniteLine
                | Self::Nurbs { .. }
                | Self::Spatial { straight: true }
                | Self::Other
        )
    }
}

/// A sketch space whose curves have a shape.
pub(super) trait Shaped: SketchSpace {
    fn shape(curve: &Self::Curve) -> Shape;
}

impl Shaped for Planar {
    fn shape(curve: &PlanarCurve) -> Shape {
        match curve {
            PlanarCurve::Point(_) | PlanarCurve::Spatial(SpatialCurve::Point(_)) => Shape::Point,
            PlanarCurve::Line { .. } => Shape::Line,
            PlanarCurve::InfiniteLine { .. } => Shape::InfiniteLine,
            PlanarCurve::Circle { .. } => Shape::Circle,
            PlanarCurve::Arc { .. } => Shape::Arc,
            PlanarCurve::Ellipse { range, .. } => Shape::Ellipse(range.is_some()),
            PlanarCurve::Parabola { range, .. } => Shape::Parabola(range.is_some()),
            PlanarCurve::Hyperbola { range, .. } => Shape::Hyperbola(range.is_some()),
            PlanarCurve::Nurbs(nurbs) => Shape::Nurbs {
                rational: nurbs.weights().is_some(),
                poles: nurbs.pole_rows().count(),
                knots: nurbs.knots().len(),
            },
            PlanarCurve::Spatial(curve) => Shape::Spatial {
                straight: Spatial::shape(curve).may_be_straight(),
            },
        }
    }
}

impl Shaped for Spatial {
    fn shape(curve: &SpatialCurve) -> Shape {
        let SpatialCurve::Bounded(curve) = curve else {
            return Shape::Point;
        };
        let bounded = curve.range.is_some();
        match &curve.carrier {
            InlineCurve::Line(_) if bounded => Shape::Line,
            InlineCurve::Line(_) => Shape::InfiniteLine,
            InlineCurve::Circle(_) if bounded => Shape::Arc,
            InlineCurve::Circle(_) => Shape::Circle,
            InlineCurve::Ellipse(_) => Shape::Ellipse(bounded),
            InlineCurve::Parabola(_) => Shape::Parabola(bounded),
            InlineCurve::Hyperbola(_) => Shape::Hyperbola(bounded),
            InlineCurve::Nurbs(nurbs) => Shape::Nurbs {
                rational: nurbs.weights().is_some(),
                poles: nurbs.control_points().len(),
                knots: nurbs.knots().len(),
            },
            InlineCurve::Polyline(_) | InlineCurve::Transformed { .. } => Shape::Other,
        }
    }
}

/// The shape of the free or the solved curve of an entity. A `Frame` is a point
/// also where it has no solved curve.
pub(super) fn stated_shape<S: Shaped>(definition: &EntityDefinition<S>) -> Option<Shape> {
    let frame = || matches!(definition, EntityDefinition::Defined { form, .. } if matches!(**form, EntityForm::Frame));
    definition
        .solved_curve()
        .map(S::shape)
        .or_else(|| frame().then_some(Shape::Point))
}

/// What the definition of a sketch entity states that the entity is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EntityShape {
    /// A curve or a point of this shape. A `Frame` is a point.
    Of(Shape),
    /// A curve of a `Conic` form, whose solved curve is not read.
    Conic,
    /// A `Text` or a `BlockInstance`, which is no curve and no point.
    NoCurve,
    /// A `Native` form, or another form with no solved curve.
    Unstated,
}

impl EntityShape {
    pub(super) fn of<S: Shaped>(definition: &EntityDefinition<S>) -> Self {
        match definition {
            EntityDefinition::Free(curve) => Self::Of(S::shape(curve)),
            EntityDefinition::Defined { form, solved } => match form.as_ref() {
                EntityForm::Frame => Self::Of(Shape::Point),
                EntityForm::Conic { .. } => Self::Conic,
                EntityForm::Text(_) | EntityForm::BlockInstance(_) => Self::NoCurve,
                EntityForm::Native(_) => Self::Unstated,
                EntityForm::Interpolated(_)
                | EntityForm::Derived(_)
                | EntityForm::Instanced { .. } => solved
                    .as_ref()
                    .map_or(Self::Unstated, |curve| Self::Of(S::shape(curve))),
            },
        }
    }

    /// Whether the entity is a point, a curve, or neither. `None` where the
    /// definition does not state it.
    pub(super) fn is_point(self) -> Option<bool> {
        match self {
            Self::Of(shape) => Some(shape == Shape::Point),
            Self::Conic => Some(false),
            Self::NoCurve | Self::Unstated => None,
        }
    }

    pub(super) fn may_be_point(self) -> bool {
        matches!(self, Self::Of(Shape::Point) | Self::Unstated)
    }

    pub(super) fn may_be_curve(self) -> bool {
        !matches!(self, Self::Of(Shape::Point) | Self::NoCurve)
    }

    pub(super) fn may_be_straight(self) -> bool {
        match self {
            Self::Of(shape) => shape.may_be_straight(),
            Self::Conic | Self::NoCurve => false,
            Self::Unstated => true,
        }
    }
}
