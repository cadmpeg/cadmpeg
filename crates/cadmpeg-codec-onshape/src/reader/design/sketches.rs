// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{FeatureId, SketchConstraintId, SketchEntityId};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityRole, Planar, PlanarCurve, Sketch, SketchEntity,
    SketchPlane, SketchSolve,
};
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::CadIr;

use super::super::sketch::{SolvedGeometry, SolvedSketch};
use super::super::{topology, Mapping};
use super::constraints;

#[derive(Default)]
pub(super) struct Outcome {
    pub(super) native: Vec<(SketchConstraintId, String)>,
    pub(super) unstated: Vec<(SketchConstraintId, String)>,
    pub(super) unread: Vec<FeatureId>,
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    inputs: &topology::Inputs<'_>,
    sources: &super::Sources<'_>,
) -> Result<Outcome, CodecError> {
    let mut outcome = Outcome::default();
    for source in inputs.sketches.borrow().iter() {
        let owner = FeatureId::mint(source.owner.as_str())
            .map_err(|_| CodecError::malformed("the sketch feature id is not an id"))?;
        let support = sources
            .features
            .iter()
            .find(|feature| feature.id == source.owner)
            .map(|feature| super::operation::picks::support(feature, "sketchPlane"))
            .transpose()
            .map_err(CodecError::malformed)?
            .unwrap_or_default();
        let (sketch, entities) =
            sketch_records(source, &owner, support).map_err(CodecError::malformed)?;
        let constraints = constraints::project(ctx, source, &entities)?;
        let entities_and_points = entities
            .len()
            .checked_add(constraints.points.len())
            .ok_or_else(|| CodecError::malformed("sketch entity count overflows"))?;
        let charge = cadmpeg_core::decode::u64_from_index(entities_and_points)
            .checked_add(cadmpeg_core::decode::u64_from_index(
                constraints.relations.len(),
            ))
            .and_then(|n| n.checked_add(1))
            .ok_or_else(|| CodecError::malformed("sketch entity charge overflows"))?;
        ctx.charge_entities(charge, "Onshape design sketch")?;
        reserve(&mut ir.design.sketches, 1)?;
        reserve(&mut ir.design.sketch_entities, entities_and_points)?;
        reserve(
            &mut ir.design.sketch_constraints,
            constraints.relations.len(),
        )?;
        ir.design.sketches.push(sketch);
        ir.design.sketch_entities.extend(entities);
        ir.design.sketch_entities.extend(constraints.points);
        ir.design.sketch_constraints.extend(constraints.relations);
        outcome.native.extend(constraints.native);
        outcome.unstated.extend(constraints.unstated);
        if source.unread {
            outcome.unread.push(owner);
        }
    }
    Ok(outcome)
}

fn reserve<T>(rows: &mut Vec<T>, count: usize) -> Result<(), CodecError> {
    rows.try_reserve(count)
        .map_err(|_| CodecError::malformed("Onshape design allocation failed"))
}

fn sketch_records(
    source: &SolvedSketch,
    owner: &FeatureId,
    support: Vec<cadmpeg_ir::design::construction::ConstructionInput>,
) -> Mapping<(Sketch, Vec<SketchEntity<Planar>>)> {
    let sketch = Sketch {
        name: source.name.clone(),
        ..Sketch::new(
            source.id.clone(),
            owner.clone(),
            SketchPlane::Placed(Box::new(Construction::new(
                support,
                Some(source.frame.value()?),
            ))),
            SketchSolve::new(EvaluationStatus::Current),
        )
    };
    let mut entities = source
        .all_entities()
        .map(|entity| entity.planar(&source.id))
        .collect::<Mapping<Vec<_>>>()?;
    let ids = source
        .all_entities()
        .map(|entity| &entity.id)
        .collect::<BTreeSet<_>>();
    let mut anchors = Vec::new();
    for entity in source.all_entities() {
        let SolvedGeometry::Text { anchor, .. } = &entity.geometry else {
            continue;
        };
        let mut name = format!("{}.anchor", entity.id);
        let id = loop {
            let id = SketchEntityId::mint(name.as_str())
                .map_err(|_| "the sketch text anchor id is invalid")?;
            if !ids.contains(&id) {
                break id;
            }
            name.push('_');
        };
        let at = FinitePoint2::new(*anchor).ok_or("the sketch text anchor is invalid")?;
        anchors.push(SketchEntity {
            roles: vec![EntityRole {
                of: entity.id.clone(),
                role: DefiningRole::Anchor,
            }],
            construction: Some(true),
            ..SketchEntity::new(
                id,
                source.id.clone(),
                EntityDefinition::Free(PlanarCurve::Point(at)),
            )
        });
    }
    entities.extend(anchors);
    Ok((sketch, entities))
}
