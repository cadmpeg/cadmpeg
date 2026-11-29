// SPDX-License-Identifier: Apache-2.0
//! Planar sketch statements from the sketch records' projection.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, FrameValue, InputReference,
};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityForm, EntityRole, Planar, PlanarCurve, Sketch,
    SketchEntity, SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::features::FeatureOperation as LegacyOperation;
use cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles;
use cadmpeg_ir::math::{portable::Portable, Point2};
use cadmpeg_ir::sketches::{
    Sketch as LegacySketch, SketchConstraint as LegacyConstraint, SketchEntity as LegacyEntity,
    SketchEntityId, SketchGeometry, SketchGeometryDefinition as Geometry, SketchId,
    SketchPlacement,
};
use cadmpeg_ir::units::{FinitePoint2, UnitVector2, UnitVector3};
use cadmpeg_ir::CadIr;

mod constraints;

/// Curve ends by sketch, endpoint record and placement.
type EndpointRoles<'a> =
    BTreeMap<&'a SketchId, BTreeMap<(&'a str, usize), Vec<(EntityRole<Planar>, FinitePoint2)>>>;

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    sketches: &[LegacySketch],
    entities: &[LegacyEntity],
    constraints: &[LegacyConstraint],
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let mut losses = Vec::new();
    let roles = endpoint_roles(entities);
    let stored_points = unique_index(entities.iter().filter_map(|entity| {
        if !matches!(entity.geometry.definition(), Geometry::Point { .. }) {
            return None;
        }
        Some(((&entity.sketch, entity.native_ref.as_deref()?), entity.id()))
    }));
    let mut taken = entities
        .iter()
        .map(|entity| entity.id().clone())
        .collect::<HashSet<_>>();
    let tolerance = ir.tolerances.linear.get();
    let kinds = ir
        .design
        .parameters
        .iter()
        .map(|parameter| (parameter.id.clone(), parameter.kind.clone()))
        .collect();
    for feature in &ir.model.features {
        let (id, block) = match feature.evaluation.definition().operation() {
            LegacyOperation::Sketch { sketch } => (sketch.id(), false),
            LegacyOperation::SketchBlockDefinition { sketch } => (sketch.as_ref(), true),
            _ => continue,
        };
        let Some(source) = id.and_then(|id| sketches.iter().find(|item| &item.id == id)) else {
            continue;
        };
        let Some(target) = ir
            .design
            .features
            .iter_mut()
            .find(|item| item.id == feature.id)
        else {
            continue;
        };
        ctx.charge_entities(1, "project Inventor v11 sketch")?;
        let (inputs, resolved) = match stored_frame(source.placement) {
            Some(frame) => (Vec::new(), Some(frame)),
            None => (
                vec![ConstructionInput {
                    role: None,
                    reference: Some(InputReference::Picks(Selection {
                        at: Anchor::Input,
                        picks: Picks::Unread,
                        native: None,
                    })),
                    value: None,
                    reversed: None,
                }],
                None,
            ),
        };
        ir.design.sketches.push(Sketch {
            id: source.id.clone(),
            owner: feature.id.clone(),
            name: source.name.clone(),
            plane: if block {
                SketchPlane::Block
            } else {
                SketchPlane::Placed(Box::new(Construction {
                    inputs,
                    after: Vec::new(),
                    solution: None,
                    mode: None,
                    resolved,
                    resolved_in: BTreeMap::default(),
                }))
            },
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
            native_ref: source.native_ref.clone(),
        });
        target.definition.operation = FeatureOperation::Sketch(source.id.clone());
        for entity in entities.iter().filter(|entity| entity.sketch == source.id) {
            ctx.charge_entities(1, "project Inventor v11 sketch entity")?;
            ir.design.sketch_entities.push(SketchEntity {
                id: entity.id().clone(),
                sketch: source.id.clone(),
                definition: planar_curve(&entity.geometry).map_or_else(
                    || EntityDefinition::Defined {
                        form: Box::new(EntityForm::Native(match entity.geometry.definition() {
                            Geometry::Native { native_kind } => native_kind.clone(),
                            _ => cadmpeg_core::nonblank_literal!("inventor:sketch_entity"),
                        })),
                        solved: None,
                    },
                    EntityDefinition::Free,
                ),
                roles: match (entity.geometry.definition(), entity.native_ref.as_deref()) {
                    (Geometry::Point { position }, Some(native))
                        if stored_points.get(&(&entity.sketch, native))
                            == Some(&Some(entity.id())) =>
                    {
                        roles_at(&roles, (&entity.sketch, native), *position, tolerance)
                    }
                    _ => Vec::new(),
                },
                construction: if entity.construction
                    || matches!(entity.geometry.definition(), Geometry::Line { .. })
                {
                    Some(entity.construction)
                } else {
                    None
                },
                centerline: None,
                native: None,
                native_options: BTreeMap::default(),
                source_settings: BTreeMap::default(),
                native_ref: entity.native_ref.clone(),
            });
        }
        for (&(native, _), candidates) in roles.get(&source.id).into_iter().flatten() {
            if stored_points.contains_key(&(&source.id, native)) {
                continue;
            }
            let Some((id, position)) = candidates.iter().find_map(|(role, position)| {
                let side = if role.role == DefiningRole::Start {
                    "start"
                } else {
                    "end"
                };
                let id = SketchEntityId::mint(format!("{}/{side}-point", role.of)).ok()?;
                (!taken.contains(&id)).then_some((id, *position))
            }) else {
                continue;
            };
            ctx.charge_entities(1, "project Inventor v11 sketch end point")?;
            taken.insert(id.clone());
            ir.design.sketch_entities.push(SketchEntity {
                id,
                sketch: source.id.clone(),
                definition: EntityDefinition::Free(PlanarCurve::Point(position)),
                roles: agreeing_roles(candidates, position, tolerance),
                construction: None,
                centerline: None,
                native: None,
                native_options: BTreeMap::default(),
                source_settings: BTreeMap::default(),
                native_ref: Some(native.to_owned()),
            });
        }
        for constraint in constraints.iter().filter(|item| item.sketch == source.id) {
            ctx.charge_entities(1, "project Inventor v11 sketch constraint")?;
            losses.extend(constraints::loss(constraint, &kinds));
            ir.design
                .sketch_constraints
                .push(constraints::project(constraint, &kinds, entities));
        }
    }
    ir.design.sketches.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketch_entities.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketch_constraints.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(losses)
}

/// The curve ends that name each endpoint record. The curves of one sketch
/// that share a native record are the placements of one block curve, numbered
/// in stored order.
fn endpoint_roles(entities: &[LegacyEntity]) -> EndpointRoles<'_> {
    let mut roles: EndpointRoles<'_> = BTreeMap::new();
    let mut placements = HashMap::<(&SketchId, &str), usize>::new();
    for curve in entities {
        let placement = curve.native_ref.as_deref().map_or(0, |native| {
            let next = placements.entry((&curve.sketch, native)).or_default();
            let placement = *next;
            *next += 1;
            placement
        });
        let (Some(ends), [start, end]) =
            (curve_ends(&curve.geometry), curve.endpoint_refs.as_slice())
        else {
            continue;
        };
        for ((reference, role), [u, v]) in [(start, DefiningRole::Start), (end, DefiningRole::End)]
            .into_iter()
            .zip(ends)
        {
            let Some(position) = FinitePoint2::new(Point2::new(u, v)) else {
                continue;
            };
            roles
                .entry(&curve.sketch)
                .or_default()
                .entry((reference.as_str(), placement))
                .or_default()
                .push((
                    EntityRole {
                        of: curve.id().clone(),
                        role,
                    },
                    position,
                ));
        }
    }
    roles
}

fn roles_at(
    roles: &EndpointRoles<'_>,
    key: (&SketchId, &str),
    point: FinitePoint2,
    tolerance: f64,
) -> Vec<EntityRole<Planar>> {
    roles.get(key.0).map_or_else(Vec::new, |points| {
        agreeing_roles(
            points
                .range((key.1, 0)..=(key.1, usize::MAX))
                .flat_map(|(_, candidates)| candidates),
            point,
            tolerance,
        )
    })
}

fn agreeing_roles<'a>(
    candidates: impl IntoIterator<Item = &'a (EntityRole<Planar>, FinitePoint2)>,
    point: FinitePoint2,
    tolerance: f64,
) -> Vec<EntityRole<Planar>> {
    let mut roles = candidates
        .into_iter()
        .filter_map(|(role, position)| {
            let distance = (point.u - position.u).portable_hypot(point.v - position.v);
            (distance <= tolerance).then(|| role.clone())
        })
        .collect::<Vec<_>>();
    roles.sort_by(|a, b| a.of.cmp(&b.of));
    roles
}

/// The curve the sketch record stored, for the geometries Inventor reads.
fn planar_curve(geometry: &SketchGeometry) -> Option<PlanarCurve> {
    Some(match geometry.definition() {
        Geometry::Point { position } => PlanarCurve::Point(*position),
        Geometry::Line { start, end } => PlanarCurve::Line {
            start: *start,
            end: *end,
        },
        Geometry::ReferenceLine { origin, direction } => {
            let [u, v] = [direction.get().u, direction.get().v];
            let length = u.portable_hypot(v);
            PlanarCurve::InfiniteLine {
                through: *origin,
                direction: UnitVector2::new([u / length, v / length])?,
            }
        }
        Geometry::Circle { center, radius } => PlanarCurve::Circle {
            center: *center,
            radius: *radius,
        },
        Geometry::Arc {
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
        Geometry::Ellipse {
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
        Geometry::Hyperbola {
            center,
            major_angle,
            major_radius,
            minor_radius,
            bounds,
        } => {
            let (sin, cos) = major_angle.get().portable_sin_cos();
            PlanarCurve::Hyperbola {
                center: *center,
                major: UnitVector2::new([cos, sin])?,
                radii: [*major_radius, *minor_radius],
                range: *bounds,
            }
        }
        Geometry::Parabola {
            vertex,
            axis_angle,
            focal_length,
            bounds,
        } => {
            let (sin, cos) = axis_angle.get().portable_sin_cos();
            PlanarCurve::Parabola {
                vertex: *vertex,
                axis: UnitVector2::new([cos, sin])?,
                focal: *focal_length,
                range: *bounds,
            }
        }
        Geometry::Nurbs { curve } => PlanarCurve::Nurbs(curve.clone()),
        Geometry::Text { .. } | Geometry::ExternalReference { .. } | Geometry::Native { .. } => {
            return None
        }
    })
}

/// The frame the sketch record stored: x is the stored u axis and z the normal.
fn stored_frame(placement: SketchPlacement) -> Option<FrameValue> {
    let (origin, normal, u_axis) = placement.resolved()?;
    let z_axis = UnitVector3::normalized_nonzero(normal)?;
    let x_axis = UnitVector3::normalized_nonzero(u_axis)?;
    let y_axis = UnitVector3::normalized(z_axis.as_raw().cross(*x_axis.as_raw()))?;
    Some(FrameValue {
        origin,
        x_axis,
        y_axis,
        z_axis,
    })
}

/// The start and end of a line, circular arc, elliptical arc, or clamped open spline.
fn curve_ends(geometry: &SketchGeometry) -> Option<[[f64; 2]; 2]> {
    match geometry.definition() {
        Geometry::Line { start, end } => Some([[start.u, start.v], [end.u, end.v]]),
        Geometry::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let at = |angle: f64| {
                let (sin, cos) = angle.portable_sin_cos();
                [center.u + radius.get() * cos, center.v + radius.get() * sin]
            };
            Some([at(start_angle.get()), at(end_angle.get())])
        }
        Geometry::Ellipse {
            center,
            major_angle,
            radii,
            bounds: Some(bounds),
        } => {
            let (major_sin, major_cos) = major_angle.get().portable_sin_cos();
            Some(bounds.map(|angle| {
                let (sin, cos) = angle.get().portable_sin_cos();
                let along = radii.major().get() * cos;
                let across = radii.minor().get() * sin;
                [
                    center.u + along * major_cos - across * major_sin,
                    center.v + along * major_sin + across * major_cos,
                ]
            }))
        }
        Geometry::Nurbs { curve } if !curve.periodic() => {
            let knots = curve.knots().as_slice();
            let degree = usize::try_from(curve.degree()).ok()?;
            if knots.first() != knots.get(degree)
                || knots.last() != knots.get(knots.len().checked_sub(degree.checked_add(1)?)?)
            {
                return None;
            }
            let [start, end] = match curve.pole_rows() {
                PcurveNurbsPoles::Polynomial { points } => [points.first()?, points.last()?],
                PcurveNurbsPoles::Rational { points } => {
                    [&points.first()?.point, &points.last()?.point]
                }
            };
            Some([[start.u, start.v], [end.u, end.v]])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
