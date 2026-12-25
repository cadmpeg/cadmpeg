// SPDX-License-Identifier: Apache-2.0
//! The shapes that the operands of a typed relation can have (§6.1).

use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, Operand, Planar, PlanarCurve, SketchRelation,
};
use cadmpeg_ir::design::selection::PrincipalEntity;

use super::View;

/// The class of an operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Point,
    Line,
    /// A circle or a circular arc.
    Circular,
    Other,
}

/// Whether the operands of `relation` have the shapes that its meaning needs.
/// An operand whose curve is not read does not refuse the relation.
pub(super) fn fit(view: &View<'_>, relation: &SketchRelation<Planar>) -> bool {
    let shape = |operand: &Operand<Planar>| shape(view, operand);
    let all = |operands: &[&Operand<Planar>], admitted: &[Shape]| {
        operands
            .iter()
            .filter_map(|operand| shape(operand))
            .all(|shape| admitted.contains(&shape))
    };
    match relation {
        SketchRelation::Coincident { a, b } => [a, b]
            .into_iter()
            .any(|operand| shape(operand).is_none_or(|shape| shape == Shape::Point)),
        SketchRelation::Horizontal { a, b: None } | SketchRelation::Vertical { a, b: None } => {
            all(&[a], &[Shape::Line])
        }
        SketchRelation::Horizontal { a, b: Some(b) }
        | SketchRelation::Vertical { a, b: Some(b) } => all(&[a, b], &[Shape::Point]),
        SketchRelation::Tangent { a, b, .. } => {
            all(&[a, b], &[Shape::Line, Shape::Circular, Shape::Other])
        }
        SketchRelation::Angle {
            between: AngleOperands::Between([a, b]),
            ..
        } => all(&[a, b], &[Shape::Line]),
        SketchRelation::Radial { of, .. } => view.curve(of).is_none_or(is_circular),
        SketchRelation::Equal { members } => {
            let members = members.iter().collect::<Vec<_>>();
            all(&members, &[Shape::Line]) || all(&members, &[Shape::Circular])
        }
        _ => true,
    }
}

fn is_circular(curve: &PlanarCurve) -> bool {
    matches!(curve, PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. })
}

/// The class of `operand`, where its curve is read.
fn shape(view: &View<'_>, operand: &Operand<Planar>) -> Option<Shape> {
    match operand {
        Operand::Frame(PrincipalEntity::Origin) => Some(Shape::Point),
        Operand::Frame(_) => Some(Shape::Line),
        Operand::Entity(id) if view.is_point(id) => Some(Shape::Point),
        Operand::Entity(id) => view.curve(id).map(|curve| match curve {
            PlanarCurve::Line { .. } | PlanarCurve::InfiniteLine { .. } => Shape::Line,
            curve if is_circular(curve) => Shape::Circular,
            _ => Shape::Other,
        }),
        Operand::Model(_) => None,
    }
}
