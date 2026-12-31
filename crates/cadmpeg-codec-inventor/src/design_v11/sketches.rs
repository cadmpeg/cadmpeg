// SPDX-License-Identifier: Apache-2.0
//! Planar sketch statements from the curves and relations read with the sketch.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(super) mod spatial;

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{unique_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{Construction, ConstructionInput, InputReference};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    BlockInstance, DefiningRole, Derivation, DerivationMode, EntityDefinition, EntityForm,
    EntityRole, Planar, PlanarCurve, Sketch, SketchEntity, SketchPlane, SketchSolve, SketchText,
    TextContent, TextLayout,
};
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::math::{portable::Portable, Point2};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::CadIr;

use crate::feature::node::NodeKind;
use crate::sketch::read::{ReadBlockInstance, ReadConstraint};

type EndpointRoles<'a> = BTreeMap<
    &'a SketchId,
    BTreeMap<(&'a str, Option<&'a SketchEntityId>, usize), Vec<(EntityRole<Planar>, FinitePoint2)>>,
>;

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
    let placed: HashMap<&SketchEntityId, (&ReadBlockInstance, &SketchEntityId)> = reads
        .block_instances
        .iter()
        .flat_map(|instance| {
            instance
                .placed
                .iter()
                .map(move |(placed, of)| (placed, (instance, of)))
        })
        .collect();
    let roles = try_endpoint_roles(&curves, &placed)?;
    let stored_points = unique_index(curves.iter().filter_map(|entity| {
        if !matches!(entity.curve.planar, Some(PlanarCurve::Point(_))) {
            return None;
        }
        let instance = placed.get(&entity.id).map(|(instance, _)| &instance.id);
        Some((
            (&entity.sketch, entity.native_ref.as_deref()?, instance),
            &entity.id,
        ))
    }));
    let tolerance = ir.tolerances.linear.get();
    let anchor_roles = reads
        .texts
        .iter()
        .map(|text| (&text.anchor_point, &text.id))
        .fold(
            HashMap::<&SketchEntityId, Vec<&SketchEntityId>>::new(),
            |mut map, (point, text)| {
                map.entry(point).or_default().push(text);
                map
            },
        );
    let mut members = Members {
        taken: curves
            .iter()
            .map(|entity| entity.id.clone())
            .chain(reads.texts.iter().map(|text| text.id.clone()))
            .collect(),
        centers: center_roles(
            &curves,
            reads
                .constraints
                .iter()
                .chain(reads.blocks.iter().flat_map(|block| &block.constraints)),
            tolerance,
        ),
        anchor_roles,
        projected_edges: reads
            .projected_edges
            .iter()
            .map(|(native, edge)| (native.as_str(), *edge))
            .collect(),
        placed,
        curves: &curves,
        roles,
        stored_points,
        tolerance,
    };
    for block in &reads.blocks {
        ctx.charge_entities(1, "project Inventor v11 sketch block")?;
        ir.design.sketches.push(Sketch {
            native_ref: native_record_id(block.native_ref.clone()),
            ..Sketch::new(
                block.id.clone(),
                block.owner.clone(),
                SketchPlane::Block,
                SketchSolve::new(EvaluationStatus::Current),
            )
        });
        members.project(ctx, ir, &block.id, &block.constraints, &mut losses)?;
    }
    for instance in &reads.block_instances {
        ctx.charge_entities(1, "project Inventor v11 sketch block instance")?;
        ir.design.sketch_entities.push(SketchEntity {
            native_ref: native_record_id(instance.native_ref.clone()),
            ..SketchEntity::new(
                instance.id.clone(),
                instance.sketch.clone(),
                EntityDefinition::Defined {
                    form: Box::new(EntityForm::BlockInstance(BlockInstance {
                        placement: Some(instance.placement),
                        ..BlockInstance::new(instance.block.clone())
                    })),
                    solved: None,
                },
            )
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
            name: source.name.clone(),
            native_ref: source.native_ref.clone().and_then(native_record_id),
            ..Sketch::new(
                source.id.clone(),
                source.owner.clone(),
                SketchPlane::Placed(Box::new(Construction {
                    inputs: vec![ConstructionInput {
                        reference: Some(InputReference::Picks(Selection::new(
                            if node.placed {
                                Anchor::Input
                            } else {
                                Anchor::Current
                            },
                            Picks::Unread,
                        ))),
                        ..ConstructionInput::new()
                    }],
                    after: Vec::new(),
                    solution: None,
                    mode: None,
                    resolved: frame,
                    resolved_in: BTreeMap::default(),
                })),
                SketchSolve::new(EvaluationStatus::Current),
            )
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
    for text in &reads.texts {
        ctx.charge_entities(1, "project Inventor v11 sketch text")?;
        let content = TextContent {
            angle: Some(Dimension::Literal(text.angle)),
            ..TextContent::new(text.content.clone())
        };
        let sketch_text = SketchText {
            layout: Some(TextLayout::Frame(text.frame.clone())),
            ..SketchText::new(content)
        };
        ir.design.sketch_entities.push(SketchEntity {
            native_ref: native_record_id(text.native_ref.clone()),
            ..SketchEntity::new(
                text.id.clone(),
                text.sketch.clone(),
                EntityDefinition::Defined {
                    form: Box::new(EntityForm::Text(Box::new(sketch_text))),
                    solved: None,
                },
            )
        });
    }
    ir.design.sketches.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketch_entities.sort_by(|a, b| a.id.cmp(&b.id));
    ir.design.sketch_constraints.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(losses)
}

struct Members<'a> {
    curves: &'a [crate::sketch::read::ReadEntity],
    roles: EndpointRoles<'a>,
    stored_points:
        HashMap<(&'a SketchId, &'a str, Option<&'a SketchEntityId>), Option<&'a SketchEntityId>>,
    centers: CenterRoles,
    anchor_roles: HashMap<&'a SketchEntityId, Vec<&'a SketchEntityId>>,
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
        let mut disagreed = 0_usize;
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
                        form: Box::new(EntityForm::Derived(Box::new(Derivation::new(
                            DerivationMode::Project,
                            Selection::named(
                                Anchor::Input,
                                vec![super::operations::selections::source_pick(*edge)],
                            )
                            .map_err(CodecError::malformed)?,
                        )))),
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
            let instance = self
                .placed
                .get(&entity.id)
                .map(|(instance, _)| &instance.id);
            let mut point_roles = match (&entity.curve.planar, entity.native_ref.as_deref()) {
                (Some(PlanarCurve::Point(position)), Some(native))
                    if self.stored_points.get(&(&entity.sketch, native, instance))
                        == Some(&Some(&entity.id)) =>
                {
                    try_roles_at(
                        &self.roles,
                        (&entity.sketch, native, instance),
                        *position,
                        self.tolerance,
                        &mut disagreed,
                    )?
                }
                _ => Vec::new(),
            };
            if let Some(center_of) = self.centers.roles.get(&entity.id) {
                point_roles.extend(center_of.iter().cloned());
            }
            if let Some(texts) = self.anchor_roles.get(&entity.id) {
                for text_id in texts {
                    point_roles.push(EntityRole {
                        of: (*text_id).clone(),
                        role: DefiningRole::Anchor,
                    });
                }
            }
            ir.design.sketch_entities.push(SketchEntity {
                roles: point_roles,
                construction: entity.construction,
                native_ref: entity.native_ref.clone().and_then(native_record_id),
                ..SketchEntity::new(entity.id.clone(), sketch.clone(), definition)
            });
        }
        for (&(native, instance, _), candidates) in self.roles.get(sketch).into_iter().flatten() {
            if self.stored_points.contains_key(&(sketch, native, instance)) {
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
            let roles = agreeing_roles(candidates, position, self.tolerance, &mut disagreed)?;
            let definition = shown(
                PlanarCurve::Point(position),
                self.placed_point(native, &roles),
            );
            ir.design.sketch_entities.push(SketchEntity {
                roles,
                native_ref: native_record_id(native.to_owned()),
                ..SketchEntity::new(id, sketch.clone(), definition)
            });
        }
        losses.extend(
            crate::loss::InventorLossCode::SketchMemberNative.counted(disagreed, |count| {
                format!(
                    "Retained {count} planar sketch endpoint role(s) natively: the point position disagrees with its curve endpoint beyond linear tolerance."
                )
            }),
        );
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
            .get(&(&instance.block, native, None))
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

#[cfg(test)]
fn endpoint_roles<'a>(
    entities: &'a [crate::sketch::read::ReadEntity],
    placed: &HashMap<&SketchEntityId, (&'a ReadBlockInstance, &SketchEntityId)>,
) -> EndpointRoles<'a> {
    try_endpoint_roles(entities, placed).expect("endpoint roles count overflow")
}

fn try_endpoint_roles<'a>(
    entities: &'a [crate::sketch::read::ReadEntity],
    placed: &HashMap<&SketchEntityId, (&'a ReadBlockInstance, &SketchEntityId)>,
) -> Result<EndpointRoles<'a>, CodecError> {
    let mut roles: EndpointRoles<'a> = BTreeMap::new();
    let mut placements = HashMap::<(&SketchId, &str, Option<&SketchEntityId>), usize>::new();
    for curve in entities {
        let instance = placed.get(&curve.id).map(|(instance, _)| &instance.id);
        let placement = match curve.native_ref.as_deref() {
            None => 0_usize,
            Some(native) => {
                let next = placements
                    .entry((&curve.sketch, native, instance))
                    .or_default();
                let placement = *next;
                *next = next.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("Inventor sketch curve placement count overflow")
                })?;
                placement
            }
        };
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
                .entry((reference.as_str(), instance, placement))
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
    Ok(roles)
}

#[cfg(test)]
fn roles_at(
    roles: &EndpointRoles<'_>,
    key: (&SketchId, &str, Option<&SketchEntityId>),
    point: FinitePoint2,
    tolerance: f64,
    disagreed: &mut usize,
) -> Vec<EntityRole<Planar>> {
    try_roles_at(roles, key, point, tolerance, disagreed)
        .expect("disagreed endpoint role count overflow")
}

fn try_roles_at(
    roles: &EndpointRoles<'_>,
    key: (&SketchId, &str, Option<&SketchEntityId>),
    point: FinitePoint2,
    tolerance: f64,
    disagreed: &mut usize,
) -> Result<Vec<EntityRole<Planar>>, CodecError> {
    match roles.get(key.0) {
        None => Ok(Vec::new()),
        Some(points) => agreeing_roles(
            points
                .range((key.1, key.2, 0)..=(key.1, key.2, usize::MAX))
                .flat_map(|(_, candidates)| candidates),
            point,
            tolerance,
            disagreed,
        ),
    }
}

fn agreeing_roles<'a>(
    candidates: impl IntoIterator<Item = &'a (EntityRole<Planar>, FinitePoint2)>,
    point: FinitePoint2,
    tolerance: f64,
    disagreed: &mut usize,
) -> Result<Vec<EntityRole<Planar>>, CodecError> {
    let mut roles = Vec::new();
    for (role, position) in candidates {
        let distance = (point.u - position.u).portable_hypot(point.v - position.v);
        if distance <= tolerance {
            roles.push(role.clone());
        } else {
            *disagreed = disagreed.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor disagreed sketch endpoint role count overflow")
            })?;
        }
    }
    roles.sort_by(|a, b| a.of.cmp(&b.of));
    Ok(roles)
}

#[cfg(test)]
mod tests;
