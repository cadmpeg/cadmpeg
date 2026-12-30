// SPDX-License-Identifier: Apache-2.0
//! The kind of shape a sketch entity is, as far as the rules read it.

use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, Planar, PlanarCurve, SketchSpace, Spatial, SpatialCurve,
};
use cadmpeg_ir::design::stated_relation::EntityClass;
use cadmpeg_ir::geometry::InlineCurve;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Point,
    Line,
    InfiniteLine,
    Circle,
    Arc,
    Ellipse(bool),
    Parabola(bool),
    Hyperbola(bool),
    Nurbs {
        rational: bool,
        poles: usize,
        knots: usize,
    },
    Spatial {
        straight: bool,
    },
    Other,
}

impl Shape {
    pub(super) const fn circular(self) -> bool {
        self.entity_class().suits_circle()
    }

    pub(super) const fn entity_class(self) -> EntityClass {
        match self {
            Self::Point => EntityClass::Point,
            Self::Line | Self::InfiniteLine => EntityClass::Line,
            Self::Circle | Self::Arc => EntityClass::Circle,
            Self::Ellipse(_) => EntityClass::Ellipse,
            Self::Parabola(_)
            | Self::Hyperbola(_)
            | Self::Nurbs { .. }
            | Self::Spatial { .. }
            | Self::Other => EntityClass::Curve,
        }
    }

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

pub(super) trait Shaped: SketchSpace {
    fn shape(curve: &Self::Curve) -> Shape;
    fn is_bounded(curve: &Self::Curve) -> bool;
}

impl Shaped for Planar {
    fn is_bounded(curve: &PlanarCurve) -> bool {
        curve.is_bounded()
    }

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
    fn is_bounded(curve: &SpatialCurve) -> bool {
        curve.is_bounded()
    }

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

pub(super) fn stated_shape<S: Shaped>(definition: &EntityDefinition<S>) -> Option<Shape> {
    let frame = || matches!(definition, EntityDefinition::Defined { form, .. } if matches!(**form, EntityForm::Frame));
    definition
        .solved_curve()
        .map(S::shape)
        .or_else(|| frame().then_some(Shape::Point))
}

pub(super) fn stated_bounded<S: Shaped>(definition: &EntityDefinition<S>) -> Option<bool> {
    let frame = || matches!(definition, EntityDefinition::Defined { form, .. } if matches!(**form, EntityForm::Frame));
    definition
        .solved_curve()
        .map(S::is_bounded)
        .or_else(|| frame().then_some(false))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EntityShape {
    Of(Shape),
    Conic,
    NoCurve,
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

    pub(super) fn is_point(self) -> Option<bool> {
        match self {
            Self::Of(shape) => Some(shape.entity_class().suits_point()),
            Self::Conic => Some(false),
            Self::NoCurve | Self::Unstated => None,
        }
    }

    pub(super) fn may_be_point(self) -> bool {
        match self {
            Self::Of(shape) => shape.entity_class().suits_point(),
            Self::Unstated => true,
            Self::Conic | Self::NoCurve => false,
        }
    }

    pub(super) fn may_be_curve(self) -> bool {
        match self {
            Self::Of(shape) => shape.entity_class().suits_curve(),
            Self::NoCurve => false,
            Self::Conic | Self::Unstated => true,
        }
    }

    pub(super) fn may_be_straight(self) -> bool {
        match self {
            Self::Of(shape) => shape.may_be_straight(),
            Self::Conic | Self::NoCurve => false,
            Self::Unstated => true,
        }
    }
}
