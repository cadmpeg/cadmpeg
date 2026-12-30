// SPDX-License-Identifier: Apache-2.0
//! The design records by identity. A repeated identity, or a member, owner,
//! sketch or parameter that a record names and the document does not hold, is
//! a malformed history, whether or not `FreeCAD` has a form for the rest of it.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::{Bound, Dimension, RefTarget};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, ParameterId, SketchId};
use cadmpeg_ir::design::ops::sketch::Sketch;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterOwner};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picks, Selection};
use cadmpeg_ir::design::walk::{Named, Reference, Visit, Walk};
use cadmpeg_ir::document::CadIr;

use super::sketch::Members;

pub(super) struct Records<'a> {
    pub(super) containers: BTreeMap<&'a ContainerId, &'a Container>,
    pub(super) features: BTreeMap<&'a FeatureId, &'a Feature>,
    pub(super) sketches: BTreeMap<&'a SketchId, (&'a Sketch, Members<'a>)>,
}

impl<'a> Records<'a> {
    pub(super) fn read(ctx: &DecodeContext<'_>, ir: &'a CadIr) -> Result<Self, CodecError> {
        let design = &ir.design;
        let containers: BTreeMap<_, _> = design.containers.iter().map(|c| (c.id(), c)).collect();
        let features: BTreeMap<_, _> = design.features.iter().map(|f| (&f.id, f)).collect();
        if containers.len() != design.containers.len() || features.len() != design.features.len() {
            return Err(CodecError::malformed("duplicate container or feature id"));
        }
        let records = Self {
            sketches: sketches(ir)?,
            containers,
            features,
        };
        records.check_members(ir)?;
        records.check_named(ctx, ir)?;
        records.check_parameters(ir)?;
        Ok(records)
    }

    fn check_members(&self, ir: &CadIr) -> Result<(), CodecError> {
        let roots = ir.design.scopes.iter().flat_map(|scope| &scope.roots);
        let members = self.containers.values().flat_map(|c| c.members());
        let mut listed = BTreeSet::new();
        for (kind, id, held) in roots
            .map(|id| ("container", id.as_str(), self.containers.contains_key(id)))
            .chain(members.map(|member| match member {
                Member::Container(id) => {
                    ("container", id.as_str(), self.containers.contains_key(id))
                }
                Member::Feature(id) => ("feature", id.as_str(), self.features.contains_key(id)),
            }))
        {
            if !held || !listed.insert((kind, id)) {
                return Err(CodecError::malformed(format_args!(
                    "missing or repeated {kind} {id}"
                )));
            }
        }
        Ok(())
    }

    fn check_named(&self, ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<(), CodecError> {
        let parameters = &ir.design.parameters;
        let mut held = Held {
            holder: "",
            sketches: self.sketches.keys().map(|id| id.as_str()).collect(),
            parameters: parameters.iter().map(|p| p.id.as_str()).collect(),
        };
        for feature in &ir.design.features {
            held.holder = feature.id.as_str();
            feature.walk(ctx, &mut held)?;
        }
        for constraint in &ir.design.sketch_constraints {
            held.holder = constraint.id.as_str();
            constraint.walk(ctx, &mut held)?;
        }
        for (id, (sketch, _)) in &self.sketches {
            if !self.features.contains_key(&sketch.owner) {
                return Err(CodecError::malformed(format_args!(
                    "sketch {id} has an unresolved owner"
                )));
            }
        }
        Ok(())
    }

    fn check_parameters(&self, ir: &CadIr) -> Result<(), CodecError> {
        let parameters = &ir.design.parameters;
        let ids: BTreeSet<_> = check_unique_parameter_ids(parameters)?;
        for parameter in parameters {
            let owned = match &parameter.owner {
                None => true,
                Some(ParameterOwner::Feature(id)) => self.features.contains_key(id),
                Some(ParameterOwner::Container(id)) => self.containers.contains_key(id),
                Some(ParameterOwner::Attribute(id)) => {
                    ir.model.attributes.iter().any(|record| &record.id == id)
                }
            };
            if !owned {
                return Err(CodecError::malformed(format_args!(
                    "parameter {} has an unresolved owner",
                    parameter.id
                )));
            }
            check_local_targets(parameter, &ids)?;
        }
        Ok(())
    }
}

pub(super) fn check_unique_parameter_ids(
    parameters: &[DesignParameter],
) -> Result<BTreeSet<&ParameterId>, CodecError> {
    let ids: BTreeSet<_> = parameters.iter().map(|parameter| &parameter.id).collect();
    if ids.len() != parameters.len() {
        return Err(CodecError::malformed("duplicate parameter id"));
    }
    Ok(ids)
}

pub(super) fn check_local_targets(
    parameter: &DesignParameter,
    known: &BTreeSet<&ParameterId>,
) -> Result<(), CodecError> {
    if let Some(target) = targets(parameter).find(|target| !known.contains(target)) {
        return Err(CodecError::malformed(format_args!(
            "parameter {}: unresolved parameter reference to {target}",
            parameter.id
        )));
    }
    Ok(())
}

/// Refuses a sketch or a parameter that a walked record names and the document
/// does not hold.
struct Held<'a> {
    holder: &'a str,
    sketches: BTreeSet<&'a str>,
    parameters: BTreeSet<&'a str>,
}

impl<'a> Visit<'a> for Held<'_> {
    fn selection<O: MemberOrder>(&mut self, selection: &'a Selection<O>) -> Result<(), CodecError> {
        let Picks::Named(picks) = &selection.picks else {
            return Ok(());
        };
        for pick in picks.as_slice() {
            if let PickTarget::Sketch(sketch)
            | PickTarget::SketchRegion { sketch, .. }
            | PickTarget::SketchLoopRegion { sketch, .. } = &pick.target
            {
                self.reference(Reference {
                    kind: Named::Sketch,
                    id: sketch.as_str(),
                })?;
            }
        }
        Ok(())
    }

    fn reference(&mut self, reference: Reference<'a>) -> Result<(), CodecError> {
        let Reference { kind, id } = reference;
        let (held, name) = match kind {
            Named::Sketch => (self.sketches.contains(id), "sketch"),
            Named::Parameter => (self.parameters.contains(id), "parameter"),
            _ => return Ok(()),
        };
        if held {
            return Ok(());
        }
        Err(CodecError::malformed(format_args!(
            "{} has no {name} {id}",
            self.holder
        )))
    }

    fn dimension<T: Bound>(&mut self, dimension: &'a Dimension<T>) -> Result<(), CodecError> {
        match dimension {
            Dimension::Literal(_) => Ok(()),
            Dimension::Parameter(id) | Dimension::Negated(id) => self.reference(Reference {
                kind: Named::Parameter,
                id: id.as_str(),
            }),
        }
    }
}

fn targets(parameter: &DesignParameter) -> impl Iterator<Item = &ParameterId> {
    let references = match &parameter.definition {
        ParameterDefinition::Expression(expression) => expression.references(),
        ParameterDefinition::Driven
        | ParameterDefinition::Assigned(_)
        | ParameterDefinition::Unset => Vec::new(),
    };
    references
        .into_iter()
        .filter_map(|reference| match &reference.target {
            RefTarget::Parameter(id) => Some(id),
            RefTarget::External { .. } => None,
        })
}

fn sketches(ir: &CadIr) -> Result<BTreeMap<&SketchId, (&Sketch, Members<'_>)>, CodecError> {
    let design = &ir.design;
    let mut sketches: BTreeMap<_, _> = design
        .sketches
        .iter()
        .map(|sketch| (&sketch.id, (sketch, Members::default())))
        .collect();
    if sketches.len() != design.sketches.len() {
        return Err(CodecError::malformed("duplicate sketch"));
    }
    let mut entities = BTreeSet::new();
    for entity in &design.sketch_entities {
        let id = &entity.id;
        if !entities.insert(id) {
            return Err(CodecError::malformed(format_args!("duplicate entity {id}")));
        }
        let Some((_, members)) = sketches.get_mut(&entity.sketch) else {
            return Err(CodecError::malformed(format_args!(
                "entity {id} has no sketch"
            )));
        };
        members.entities.push(entity);
    }
    let mut constraints = BTreeSet::new();
    for constraint in &design.sketch_constraints {
        let id = &constraint.id;
        if !constraints.insert(id) {
            return Err(CodecError::malformed(format_args!(
                "duplicate constraint {id}"
            )));
        }
        let Some((_, members)) = sketches.get_mut(&constraint.sketch) else {
            return Err(CodecError::malformed(format_args!(
                "constraint {id} has no sketch"
            )));
        };
        members.constraints.push(constraint);
    }
    Ok(sketches)
}
