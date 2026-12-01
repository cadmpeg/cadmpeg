// SPDX-License-Identifier: Apache-2.0
//! The sketch types of the earlier design model as the arrangement reads them.

use std::borrow::Cow;
use std::f64::consts::TAU;

use super::{ArrangedEntity, TrimmedUse};
use crate::design::ops::sketch::PlanarCurve;
use crate::features::profiles::SketchProfileBoundaryUse;
use crate::math::portable::Portable;
use crate::sketches::{SketchEntity, SketchGeometryDefinition};
use crate::units::UnitVector2;

impl<'a> From<&'a SketchEntity> for ArrangedEntity<'a> {
    fn from(entity: &'a SketchEntity) -> Self {
        Self {
            id: entity.id(),
            sketch: &entity.sketch,
            construction: entity.construction,
            curve: curve(entity).map(Cow::Owned),
        }
    }
}

fn curve(entity: &SketchEntity) -> Option<PlanarCurve> {
    Some(match entity.geometry.definition() {
        SketchGeometryDefinition::Point { position } => PlanarCurve::Point(*position),
        SketchGeometryDefinition::Line { start, end } => PlanarCurve::Line {
            start: *start,
            end: *end,
        },
        SketchGeometryDefinition::Circle { center, radius } => PlanarCurve::Circle {
            center: *center,
            radius: *radius,
        },
        // An arc of this model runs counterclockwise by `end - start`.
        // One whose end angle is below its start angle may be stored by a
        // source that wraps the end past one turn.
        SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } if (0.0..TAU).contains(&(end_angle.get() - start_angle.get())) => PlanarCurve::Arc {
            center: *center,
            radius: *radius,
            start: *start_angle,
            end: *end_angle,
        },
        SketchGeometryDefinition::Ellipse {
            center,
            major_angle,
            radii,
            bounds,
        } => {
            let (sin, cos) = major_angle.get().portable_sin_cos();
            PlanarCurve::Ellipse {
                center: *center,
                major: UnitVector2::new([cos, sin])?,
                radii: [radii.major(), radii.minor()],
                range: *bounds,
            }
        }
        SketchGeometryDefinition::Nurbs { curve } => PlanarCurve::Nurbs(curve.clone()),
        _ => return None,
    })
}

impl<'a> From<&'a SketchProfileBoundaryUse> for TrimmedUse<'a> {
    fn from(usage: &'a SketchProfileBoundaryUse) -> Self {
        Self {
            entity: &usage.entity,
            interval: usage.parameter_range.endpoints(),
            reversed: usage.reversed,
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
