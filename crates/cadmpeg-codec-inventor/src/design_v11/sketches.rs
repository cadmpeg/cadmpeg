// SPDX-License-Identifier: Apache-2.0
//! Planar sketch statements from the curves and relations read with the sketch.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{Construction, ConstructionInput, InputReference};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityForm, EntityRole, Planar, PlanarCurve, Sketch,
    SketchEntity, SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::math::{portable::Portable, Point2};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::CadIr;

use crate::feature::node::NodeKind;

/// Curve ends by sketch, endpoint record and placement.
type EndpointRoles<'a> =
    BTreeMap<&'a SketchId, BTreeMap<(&'a str, usize), Vec<(EntityRole<Planar>, FinitePoint2)>>>;

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    reads: super::Reads<'_>,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let super::Reads {
        sketches: reads,
        nodes,
        ..
    } = reads;
    let mut losses = Vec::new();
    let roles = endpoint_roles(&reads.entities);
    let stored_points = unique_index(reads.entities.iter().filter_map(|entity| {
        if !matches!(entity.curve.planar, Some(PlanarCurve::Point(_))) {
            return None;
        }
        Some(((&entity.sketch, entity.native_ref.as_deref()?), &entity.id))
    }));
    let mut taken = reads
        .entities
        .iter()
        .map(|entity| entity.id.clone())
        .collect::<HashSet<_>>();
    let tolerance = ir.tolerances.linear.get();
    for (source, partial) in reads
        .sketches
        .iter()
        .map(|s| (s, false))
        .chain(reads.partial_sketches.iter().map(|s| (s, true)))
    {
        if !nodes
            .nodes
            .iter()
            .any(|node| node.id == source.owner && node.kind == NodeKind::Sketch)
        {
            continue;
        }
        let Some(target) = ir
            .design
            .features
            .iter_mut()
            .find(|item| item.id == source.owner)
        else {
            continue;
        };
        ctx.charge_entities(1, "project Inventor v11 sketch")?;
        let frame = source
            .frame
            .clone()
            .filter(|frame| frame.is_orthonormal(&ir.tolerances));
        if source.frame.is_some() && frame.is_none() {
            losses.push(
                crate::loss::InventorLossCode::FeatureDesignOperationNative.note(format!(
                    "Feature {} has an incomplete operation: its sketch {}.",
                    source.owner,
                    super::AXES_REFUSED
                )),
            );
        }
        let (inputs, resolved) = match frame {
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
            owner: source.owner.clone(),
            name: source.name.clone(),
            plane: SketchPlane::Placed(Box::new(Construction {
                inputs,
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved,
                resolved_in: BTreeMap::default(),
            })),
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
            native_ref: source.native_ref.clone().and_then(native_record_id),
        });
        target.definition.operation = FeatureOperation::Sketch(source.id.clone());
        if partial {
            target.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            losses.push(
                crate::loss::InventorLossCode::FeatureDesignOperationNative.note(format!(
                    "Feature {} has sketch members that are not stated.",
                    source.owner
                )),
            );
        }
        for entity in reads
            .entities
            .iter()
            .filter(|entity| entity.sketch == source.id)
        {
            ctx.charge_entities(1, "project Inventor v11 sketch entity")?;
            let definition = match &entity.curve.planar {
                Some(curve) => EntityDefinition::Free(curve.clone()),
                None => EntityDefinition::Defined {
                    form: Box::new(EntityForm::Native(
                        entity.curve.native_kind.clone().unwrap_or_else(|| {
                            cadmpeg_core::nonblank_literal!("inventor:sketch_entity")
                        }),
                    )),
                    solved: None,
                },
            };
            let point_roles = match (&entity.curve.planar, entity.native_ref.as_deref()) {
                (Some(PlanarCurve::Point(position)), Some(native))
                    if stored_points.get(&(&entity.sketch, native)) == Some(&Some(&entity.id)) =>
                {
                    roles_at(&roles, (&entity.sketch, native), *position, tolerance)
                }
                _ => Vec::new(),
            };
            let construction = if entity.construction
                || matches!(entity.curve.planar, Some(PlanarCurve::Line { .. }))
            {
                Some(entity.construction)
            } else {
                None
            };
            ir.design.sketch_entities.push(SketchEntity {
                id: entity.id.clone(),
                sketch: source.id.clone(),
                definition,
                roles: point_roles,
                construction,
                centerline: None,
                native: None,
                native_options: BTreeMap::default(),
                source_settings: BTreeMap::default(),
                native_ref: entity.native_ref.clone().and_then(native_record_id),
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
                native_ref: native_record_id(native.to_owned()),
            });
        }
        for constraint in reads
            .constraints
            .iter()
            .filter(|item| item.design.sketch == source.id)
        {
            ctx.charge_entities(1, "project Inventor v11 sketch constraint")?;
            losses.extend(constraint.loss.clone());
            ir.design.sketch_constraints.push(constraint.design.clone());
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
fn endpoint_roles(entities: &[crate::sketch::read::ReadEntity]) -> EndpointRoles<'_> {
    let mut roles: EndpointRoles<'_> = BTreeMap::new();
    let mut placements = HashMap::<(&SketchId, &str), usize>::new();
    for curve in entities {
        let placement = curve.native_ref.as_deref().map_or(0, |native| {
            let next = placements.entry((&curve.sketch, native)).or_default();
            let placement = *next;
            *next += 1;
            placement
        });
        let (Some(ends), [start, end]) = (curve.curve.ends, curve.endpoint_refs.as_slice()) else {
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
                        of: curve.id.clone(),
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

#[cfg(test)]
mod tests;
