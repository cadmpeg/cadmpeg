// SPDX-License-Identifier: Apache-2.0
//! Planar sketch statements from the curves and relations read with the sketch.

pub(super) mod spatial;

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{Construction, ConstructionInput, InputReference};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    BlockInstance, DefiningRole, Derivation, DerivationMode, EntityDefinition, EntityForm,
    EntityRole, Planar, PlanarCurve, Sketch, SketchEntity, SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::math::{portable::Portable, Point2};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::CadIr;

use crate::feature::node::NodeKind;
use crate::sketch::read::{ReadBlockInstance, ReadConstraint};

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
    let curves = reads
        .curve_entities()
        .iter()
        .chain(reads.blocks.iter().flat_map(|block| &block.entities))
        .cloned()
        .collect::<Vec<_>>();
    let roles = endpoint_roles(&curves);
    let stored_points = unique_index(curves.iter().filter_map(|entity| {
        if !matches!(entity.curve.planar, Some(PlanarCurve::Point(_))) {
            return None;
        }
        Some(((&entity.sketch, entity.native_ref.as_deref()?), &entity.id))
    }));
    let tolerance = ir.tolerances.linear.get();
    let mut members = Members {
        taken: curves.iter().map(|entity| entity.id.clone()).collect(),
        centers: center_roles(
            &curves,
            reads
                .constraints
                .iter()
                .chain(reads.blocks.iter().flat_map(|block| &block.constraints)),
            tolerance,
        ),
        projected_edges: reads
            .projected_edges
            .iter()
            .map(|(native, edge)| (native.as_str(), *edge))
            .collect(),
        placed: reads
            .block_instances
            .iter()
            .flat_map(|instance| {
                instance
                    .placed
                    .iter()
                    .map(move |(placed, of)| (placed, (instance, of)))
            })
            .collect(),
        curves: &curves,
        roles,
        stored_points,
        tolerance,
    };
    for block in &reads.blocks {
        ctx.charge_entities(1, "project Inventor v11 sketch block")?;
        ir.design.sketches.push(Sketch {
            loops: Vec::new(),
            id: block.id.clone(),
            owner: block.owner.clone(),
            name: None,
            plane: SketchPlane::Block,
            origin: None,
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
            native_ref: native_record_id(block.native_ref.clone()),
        });
        members.project(ctx, ir, &block.id, &block.constraints, &mut losses)?;
    }
    for instance in &reads.block_instances {
        ctx.charge_entities(1, "project Inventor v11 sketch block instance")?;
        ir.design.sketch_entities.push(SketchEntity {
            id: instance.id.clone(),
            sketch: instance.sketch.clone(),
            definition: EntityDefinition::Defined {
                form: Box::new(EntityForm::BlockInstance(BlockInstance {
                    block: instance.block.clone(),
                    angle: None,
                    scale: None,
                    placement: Some(instance.placement),
                })),
                solved: None,
            },
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
            native_ref: native_record_id(instance.native_ref.clone()),
        });
    }
    for (source, partial) in reads
        .sketches
        .iter()
        .map(|s| (s, false))
        .chain(reads.partial_sketches.iter().map(|s| (s, true)))
    {
        let Some(node) = nodes
            .nodes
            .iter()
            .find(|node| node.id == source.owner && node.kind == NodeKind::Sketch)
        else {
            continue;
        };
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
        ir.design.sketches.push(Sketch {
            loops: Vec::new(),
            id: source.id.clone(),
            owner: source.owner.clone(),
            name: source.name.clone(),
            plane: SketchPlane::Placed(Box::new(Construction {
                inputs: vec![ConstructionInput {
                    role: None,
                    reference: Some(InputReference::Picks(Selection {
                        at: if node.placed {
                            Anchor::Input
                        } else {
                            Anchor::Current
                        },
                        picks: Picks::Unread,
                        native: None,
                    })),
                    value: None,
                    reversed: None,
                }],
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: frame,
                resolved_in: BTreeMap::default(),
            })),
            origin: None,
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
        members.project(ctx, ir, &source.id, &reads.constraints, &mut losses)?;
    }
    ir.design.sketches.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketch_entities.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketch_constraints.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(losses)
}

struct Members<'a> {
    curves: &'a [crate::sketch::read::ReadEntity],
    roles: EndpointRoles<'a>,
    stored_points: HashMap<(&'a SketchId, &'a str), Option<&'a SketchEntityId>>,
    centers: CenterRoles,
    projected_edges: HashMap<&'a str, u32>,
    /// The block instance and the definition curve of each placed curve.
    placed: HashMap<&'a SketchEntityId, (&'a ReadBlockInstance, &'a SketchEntityId)>,
    taken: HashSet<SketchEntityId>,
    tolerance: f64,
}

impl Members<'_> {
    /// States the entities and the relations of one sketch or block.
    fn project(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        sketch: &SketchId,
        constraints: &[ReadConstraint],
        losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    ) -> Result<(), CodecError> {
        for entity in self.curves.iter().filter(|entity| entity.sketch == *sketch) {
            ctx.charge_entities(1, "project Inventor v11 sketch entity")?;
            let instanced =
                self.placed
                    .get(&entity.id)
                    .map(|(instance, of)| EntityForm::Instanced {
                        instance: instance.id.clone(),
                        of: (*of).clone(),
                    });
            let definition = match &entity.curve.planar {
                Some(curve) if instanced.is_some() => shown(curve.clone(), instanced),
                Some(curve) => match entity
                    .native_ref
                    .as_deref()
                    .and_then(|native| self.projected_edges.get(native))
                {
                    Some(edge) => EntityDefinition::Defined {
                        form: Box::new(EntityForm::Derived(Box::new(Derivation {
                            mode: DerivationMode::Project,
                            source: super::operations::projected_source(*edge)
                                .map_err(CodecError::malformed)?,
                            piece: None,
                            link: None,
                        }))),
                        solved: Some(curve.clone()),
                    },
                    None => EntityDefinition::Free(curve.clone()),
                },
                None => EntityDefinition::Defined {
                    form: Box::new(EntityForm::Native(
                        entity.curve.native_kind.clone().unwrap_or_else(|| {
                            cadmpeg_core::nonblank_literal!("inventor:sketch_entity")
                        }),
                    )),
                    solved: None,
                },
            };
            let mut point_roles = match (&entity.curve.planar, entity.native_ref.as_deref()) {
                (Some(PlanarCurve::Point(position)), Some(native))
                    if self.stored_points.get(&(&entity.sketch, native))
                        == Some(&Some(&entity.id)) =>
                {
                    roles_at(
                        &self.roles,
                        (&entity.sketch, native),
                        *position,
                        self.tolerance,
                    )
                }
                _ => Vec::new(),
            };
            if let Some(center_of) = self.centers.roles.get(&entity.id) {
                point_roles.extend(center_of.iter().cloned());
            }
            let construction = if entity.construction
                || matches!(entity.curve.planar, Some(PlanarCurve::Line { .. }))
            {
                Some(entity.construction)
            } else {
                None
            };
            ir.design.sketch_entities.push(SketchEntity {
                id: entity.id.clone(),
                sketch: sketch.clone(),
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
        for (&(native, _), candidates) in self.roles.get(sketch).into_iter().flatten() {
            if self.stored_points.contains_key(&(sketch, native)) {
                continue;
            }
            let Some((id, position)) = candidates.iter().find_map(|(role, position)| {
                let side = if role.role == DefiningRole::Start {
                    "start"
                } else {
                    "end"
                };
                let id = SketchEntityId::mint(format!("{}/{side}-point", role.of)).ok()?;
                (!self.taken.contains(&id)).then_some((id, *position))
            }) else {
                continue;
            };
            ctx.charge_entities(1, "project Inventor v11 sketch end point")?;
            self.taken.insert(id.clone());
            let roles = agreeing_roles(candidates, position, self.tolerance);
            ir.design.sketch_entities.push(SketchEntity {
                id,
                sketch: sketch.clone(),
                definition: shown(
                    PlanarCurve::Point(position),
                    self.placed_point(native, &roles),
                ),
                roles,
                construction: None,
                centerline: None,
                native: None,
                native_options: BTreeMap::default(),
                source_settings: BTreeMap::default(),
                native_ref: native_record_id(native.to_owned()),
            });
        }
        for constraint in constraints.iter().filter(|item| {
            item.design.sketch == *sketch && !self.centers.stated.contains(&item.design.id)
        }) {
            ctx.charge_entities(1, "project Inventor v11 sketch constraint")?;
            losses.extend(constraint.loss.clone());
            ir.design.sketch_constraints.push(constraint.design.clone());
        }
        Ok(())
    }

    /// The point entity of the block definition that a placed end point shows.
    fn placed_point(
        &self,
        native: &str,
        roles: &[EntityRole<Planar>],
    ) -> Option<EntityForm<Planar>> {
        let (instance, _) = self.placed.get(&roles.first()?.of)?;
        let of = self
            .stored_points
            .get(&(&instance.block, native))
            .copied()??;
        Some(EntityForm::Instanced {
            instance: instance.id.clone(),
            of: of.clone(),
        })
    }
}

fn shown(curve: PlanarCurve, form: Option<EntityForm<Planar>>) -> EntityDefinition<Planar> {
    match form {
        Some(form) => EntityDefinition::Defined {
            form: Box::new(form),
            solved: Some(curve),
        },
        None => EntityDefinition::Free(curve),
    }
}

struct CenterRoles {
    roles: HashMap<SketchEntityId, Vec<EntityRole<Planar>>>,
    stated: HashSet<SketchConstraintId>,
}

fn center_roles<'a>(
    entities: &[crate::sketch::read::ReadEntity],
    constraints: impl IntoIterator<Item = &'a ReadConstraint>,
    tolerance: f64,
) -> CenterRoles {
    let planar = entities
        .iter()
        .filter_map(|entity| Some((&entity.id, entity.curve.planar.as_ref()?)))
        .collect::<HashMap<_, _>>();
    let mut centers = CenterRoles {
        roles: HashMap::new(),
        stated: HashSet::new(),
    };
    for constraint in constraints {
        let Some(binding) = &constraint.center else {
            continue;
        };
        let (
            Some(
                PlanarCurve::Circle { center, .. }
                | PlanarCurve::Arc { center, .. }
                | PlanarCurve::Ellipse { center, .. },
            ),
            Some(PlanarCurve::Point(point)),
        ) = (
            planar.get(&binding.curve).copied(),
            planar.get(&binding.point).copied(),
        )
        else {
            continue;
        };
        let distance = (center.u - point.u).portable_hypot(center.v - point.v);
        if distance > tolerance {
            continue;
        }
        let role = EntityRole {
            of: binding.curve.clone(),
            role: DefiningRole::Center,
        };
        let roles = centers.roles.entry(binding.point.clone()).or_default();
        if !roles.contains(&role) {
            roles.push(role);
        }
        centers.stated.insert(constraint.design.id.clone());
    }
    centers
}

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
