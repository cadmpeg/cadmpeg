// SPDX-License-Identifier: Apache-2.0
//! The placements of an assembly, stated as bodies. The writer has no product
//! structure, so each occurrence of a body becomes a body of its own under
//! the placement of the occurrence.

use std::borrow::Cow;
use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::{EntityRewrite, Model};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::topology::body_reach::{BodyIndex, UsedRecord};
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::loss::IgesLossCode;

struct Instance<'a> {
    ctx: &'a DecodeContext<'a>,
    copied: &'a dyn Fn(&str) -> bool,
    number: usize,
}

impl EntityRewrite for Instance<'_> {
    type Error = CodecError;

    fn rewrite<T: RewriteIdentities>(&mut self, entity: T) -> Result<T, CodecError> {
        let mut map = IdentityMap::new(|id: &str| {
            Ok(if (self.copied)(id) {
                format!(
                    "iges:writer:instance#{}@{}",
                    self.number,
                    id.replace('#', "/")
                )
            } else {
                id.to_owned()
            })
        });
        let rewritten = entity.rewrite_identities(self.ctx, &mut map);
        map.finish()?;
        rewritten
    }
}

fn place(body: &mut Body, placement: Transform) -> Result<(), CodecError> {
    let transform = match body.transform {
        Some(own) => placement.compose(own).map_err(CodecError::malformed)?,
        None => placement,
    };
    body.transform = (transform != Transform::identity()).then_some(transform);
    Ok(())
}

/// `ir` with one body for each occurrence that shows a body. The first
/// occurrence takes the body itself, and each other one a copy of it with its
/// geometry and its appearance. A body that no occurrence shows, such as the
/// one of a suppressed component, is left out.
pub(super) fn occurrences_as_bodies<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
) -> Result<(Cow<'ir, CadIr>, Vec<LossNote>), CodecError> {
    if ir.model.occurrences.is_empty() {
        return Ok((Cow::Borrowed(ir), Vec::new()));
    }
    let placements = match cadmpeg_ir::products::placed::placements(ir) {
        Ok(placements) => placements.bodies,
        Err(reason) => {
            let loss = IgesLossCode::WriterPlacementUnresolved.note(format!(
                "{}; each body is written once, without the placement of an occurrence",
                reason.message()
            ));
            return Ok((Cow::Borrowed(ir), vec![loss]));
        }
    };
    let mut placed = BTreeMap::<&str, Vec<Transform>>::new();
    for (body, placement) in &placements {
        placed.entry(body.as_str()).or_default().push(*placement);
    }
    let as_stated = ir.geometry.bodies.iter().all(|body| {
        placed
            .get(body.id.as_str())
            .is_some_and(|at| at.as_slice() == [Transform::identity()])
    });
    if as_stated {
        return Ok((Cow::Borrowed(ir), Vec::new()));
    }
    let index = BodyIndex::new(&ir.geometry);
    let geometry = &ir.geometry;
    let curves = geometry.procedural_curves.iter().filter_map(|curve| {
        let carrier = geometry.procedural_curve_owner(&curve.id)?;
        Some((carrier.as_str(), curve.id.as_str()))
    });
    let surfaces = geometry.procedural_surfaces.iter().filter_map(|surface| {
        let carrier = geometry.procedural_surface_owner(&surface.id)?;
        Some((carrier.as_str(), surface.id.as_str()))
    });
    let owned_constructions: Vec<(&str, &str)> = curves.chain(surfaces).collect();
    let mut written = ir.clone();
    let mut unplaced = Vec::new();
    for body in &ir.geometry.bodies {
        let Some((_, others)) = placed.get(body.id.as_str()).and_then(|at| at.split_first()) else {
            unplaced.push(body.id.as_str());
            continue;
        };
        if others.is_empty() {
            continue;
        }
        let mut reached = index.reach(UsedRecord::Body(&body.id));
        let constructions: Vec<&str> = owned_constructions
            .iter()
            .filter(|(carrier, _)| reached.contains(carrier))
            .map(|(_, construction)| *construction)
            .collect();
        reached.extend(constructions);
        let own = ir.geometry.subset(|id| reached.contains(id));
        let appearance_bindings: Vec<_> = ir
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| binding.target.path.is_none() && binding.target.state.is_none())
            .filter(|binding| {
                let record = binding.target.entity.record_id();
                record.is_some_and(|id| reached.contains(id))
            })
            .cloned()
            .collect();
        let bindings: std::collections::BTreeSet<String> = appearance_bindings
            .iter()
            .map(|binding| binding.id.as_str().to_owned())
            .collect();
        for (at, placement) in others.iter().enumerate() {
            let mut copy = own.clone();
            for body in &mut copy.bodies {
                place(body, *placement)?;
            }
            let mut instance = Instance {
                ctx,
                copied: &|id| reached.contains(id) || bindings.contains(id),
                number: at + 2,
            };
            written.geometry.extend_rewritten(copy, &mut instance)?;
            let mut model = Model::default();
            model.appearance_bindings.clone_from(&appearance_bindings);
            written.model.extend_rewritten(model, &mut instance)?;
        }
    }
    for body in &mut written.geometry.bodies {
        if let Some(first) = placed.get(body.id.as_str()).and_then(|at| at.first()) {
            place(body, *first)?;
        }
    }
    let mut losses = Vec::new();
    if let Some(first) = unplaced.first() {
        losses.push(IgesLossCode::WriterUnplacedBodyOmitted.note(format!(
            "{} body(s) are not written: no occurrence shows them, first {first}",
            unplaced.len()
        )));
        let kept: Vec<_> = written
            .geometry
            .bodies
            .iter()
            .filter(|body| !unplaced.contains(&body.id.as_str()))
            .map(|body| &body.id)
            .collect();
        let index = BodyIndex::new(&written.geometry);
        let mut used = std::collections::HashSet::new();
        for body in kept {
            index.walk(UsedRecord::Body(body), |record| {
                used.insert(record.as_str().to_owned())
            });
        }
        let own_index = BodyIndex::new(&ir.geometry);
        let mut dropped = std::collections::HashSet::new();
        for body in ir.geometry.bodies.iter().map(|body| &body.id) {
            if unplaced.contains(&body.as_str()) {
                own_index.walk(UsedRecord::Body(body), |record| {
                    !used.contains(record.as_str()) && dropped.insert(record.as_str().to_owned())
                });
            }
        }
        written.geometry.cut_to(|id| !dropped.contains(id));
    }
    Ok((Cow::Owned(written), losses))
}

#[cfg(test)]
mod tests;
