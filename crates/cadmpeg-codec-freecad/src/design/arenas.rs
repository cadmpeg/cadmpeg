// SPDX-License-Identifier: Apache-2.0
//! The copies of the design records in the parameter, sketch and feature
//! arenas, for the writers that read them. No decision of the decoder reads
//! them.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::projection::restated::Restater;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::evaluation::FeatureEvaluation;
use cadmpeg_ir::features::operation_settings::FuzzyTolerance;
use cadmpeg_ir::features::parameters::{DesignParameter, ParameterValue};
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::{
    Feature, FeatureContent, FeatureDefinition, FeatureId, FeatureOperation, ParameterId,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::sketches::SketchId;
use cadmpeg_ir::transform::Transform;

use super::feature::{ReadFeature, ReadFuzzy};
use super::operation::ReadOperation;
use super::stored::{FileParameters, StoredParameter, StoredValue};
use super::v11::sketches::StoredSketches;
use super::v11::{body_container, History, Source};
use super::ReadFrame;
use crate::native::PropertyRecord;
use crate::persistence::Graph;

mod operation;
mod sketch;

/// What only the copies hold.
#[derive(Default)]
pub(crate) struct Copies {
    /// The facts of each design object, by the id of the object.
    pub(super) objects: BTreeMap<String, ObjectFacts>,
    /// The placement of each sketch, as its object stores it.
    pub(super) frames: BTreeMap<SketchId, ReadFrame>,
    /// The parameters in the order of their dependencies.
    pub(super) parameters: Vec<ParameterOrder>,
}

/// What only the copy of one design object holds.
#[derive(Default)]
pub(super) struct ObjectFacts {
    /// The object is in a cycle of objects.
    pub(super) cyclic: bool,
    /// The object owns a parameter in a cycle of parameters.
    pub(super) in_parameter_cycle: bool,
    /// The stored shape of the object stands for its operation.
    pub(super) stored: bool,
    /// The frame of a primitive in the document.
    pub(super) frame: Option<Transform>,
}

/// The place of one parameter among the copies.
pub(super) struct ParameterOrder {
    /// Its index in the parameters read.
    pub(super) index: usize,
    pub(super) dependencies: Vec<ParameterId>,
}

/// What the decoder read that the arenas hold copies of.
pub(crate) struct Read {
    pub(crate) graph: Graph,
    pub(crate) parameters: FileParameters,
    pub(crate) features: Vec<ReadFeature>,
    pub(crate) sketches: StoredSketches,
    pub(crate) copies: Copies,
}

/// Writes the parameter, sketch and feature arenas of `ir`, and what the
/// design restates of them. The arenas stay empty where they cannot hold a
/// record.
pub(crate) fn fill(
    ctx: &DecodeContext<'_>,
    read: &Read,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    match copy(ctx, read, ir, losses) {
        Ok(()) => Ok(()),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(_) => Ok(()),
    }
}

fn copy(
    ctx: &DecodeContext<'_>,
    read: &Read,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let sketches = sketch::copy(&read.sketches, &read.copies.frames, losses)?;
    let parameters = parameters(&read.copies.parameters, &read.parameters)?;
    let mut features = Vec::new();
    let mut own = BTreeSet::new();
    let records = Records::of(ctx, read, ir);
    for feature in &read.features {
        let (copy, is_own) = records.feature(feature)?;
        if is_own {
            own.insert(&feature.id);
        }
        features.push(copy);
    }
    let containers = ir
        .design
        .containers
        .iter()
        .map(|container| container.id().as_str())
        .collect::<BTreeSet<_>>();
    let source = Source::of(&read.graph.objects, &read.graph.properties);
    for body in History::of(&read.features, &source).bodies {
        let container = body_container(&body.read.id);
        if !containers.contains(container.as_str()) {
            continue;
        }
        let mut cut = Vec::new();
        if !own.contains(&body.read.id)
            || body.tree.children != body.members
            || body.tree.tip != body.tip
        {
            cut.push("definition");
            if !body.read.dependencies.is_empty() {
                cut.push("dependencies");
            }
        }
        if !body.read.name.trim().is_empty() {
            cut.push("name");
        }
        if body.read.suppressed.is_some() {
            cut.push("suppressed");
        }
        ir.model.restated_mut().record(
            body.read.id.as_str(),
            Restater::Record(container.as_str().to_owned()),
            cut,
        );
    }
    ir.model.parameters.extend(parameters);
    ir.model.sketches.extend(sketches.sketches);
    ir.model.sketch_entities.extend(sketches.entities);
    ir.model.sketch_constraints.extend(sketches.constraints);
    ir.model.features.extend(features);
    Ok(())
}

/// The copies of the parameters in `order`. The parameters of one feature take
/// its ordinals in that order.
fn parameters(
    order: &[ParameterOrder],
    stored: &FileParameters,
) -> Result<Vec<DesignParameter>, CodecError> {
    let mut ordinals = HashMap::<Option<&FeatureId>, Vec<u32>>::new();
    for parameter in &stored.parameters {
        ordinals
            .entry(parameter.owner.as_ref())
            .or_default()
            .push(parameter.position);
    }
    for ordinals in ordinals.values_mut() {
        ordinals.sort_unstable_by(|first, second| second.cmp(first));
    }
    order
        .iter()
        .map(|place| {
            let read = stored.parameters.get(place.index);
            let ordinal = read.and_then(|read| ordinals.get_mut(&read.owner.as_ref())?.pop());
            let (Some(read), Some(ordinal)) = (read, ordinal) else {
                return Err(CodecError::malformed("parameter copy names no parameter"));
            };
            parameter(read, ordinal, place.dependencies.clone())
        })
        .collect()
}

fn parameter(
    stored: &StoredParameter,
    ordinal: u32,
    dependencies: Vec<ParameterId>,
) -> Result<DesignParameter, CodecError> {
    Ok(DesignParameter {
        product_definition: None,
        id: stored.id.clone(),
        owner: stored.owner.clone(),
        ordinal,
        name: stored.name.clone(),
        expression: stored.expression.clone(),
        display: None,
        value: stored.value.as_ref().map(value),
        dependencies: DistinctMembers::try_from(dependencies)?,
        properties: stored.properties.clone(),
        pmi: None,
        native_ref: stored.native_ref.clone(),
    })
}

fn value(value: &StoredValue) -> ParameterValue {
    match value {
        StoredValue::Length(value) => ParameterValue::Length(*value),
        StoredValue::Angle(value) => ParameterValue::Angle(*value),
        StoredValue::Real(value) => ParameterValue::Real(*value),
        StoredValue::Integer(value) => ParameterValue::Integer(*value),
        StoredValue::String(value) => ParameterValue::String(value.clone()),
    }
}

/// What the copies of the features read beside them.
struct Records<'a> {
    ctx: &'a DecodeContext<'a>,
    facts: &'a BTreeMap<String, ObjectFacts>,
    /// The properties of each object.
    owned: HashMap<&'a str, Vec<&'a PropertyRecord>>,
    ordinals: HashMap<&'a FeatureId, u64>,
    /// The current bodies.
    bodies: BTreeSet<&'a str>,
}

impl<'a> Records<'a> {
    fn of(ctx: &'a DecodeContext<'_>, read: &'a Read, ir: &'a CadIr) -> Self {
        let mut owned = HashMap::<_, Vec<_>>::new();
        for property in &read.graph.properties {
            owned
                .entry(property.owner.as_str())
                .or_default()
                .push(property);
        }
        Self {
            ctx,
            facts: &read.copies.objects,
            owned,
            ordinals: read
                .features
                .iter()
                .map(|feature| (&feature.id, feature.ordinal))
                .collect(),
            bodies: ir
                .geometry
                .bodies
                .iter()
                .map(|body| body.id.as_str())
                .collect(),
        }
    }

    /// The copy of `feature`, and whether its operation is the one read.
    fn feature(&self, feature: &ReadFeature) -> Result<(Feature, bool), CodecError> {
        let facts = self
            .facts
            .get(&feature.object)
            .ok_or_else(|| CodecError::malformed("feature copy names no object"))?;
        let owned = self
            .owned
            .get(feature.object.as_str())
            .map_or(&[][..], Vec::as_slice);
        let operation = feature
            .operation
            .arena(&feature.kind, facts.frame)
            .filter(|operation| match operation {
                // A primitive that is not placed is kept native.
                FeatureOperation::Primitive {
                    placement: None, ..
                } => !super::primitive_placement::carries_frame(owned),
                _ => true,
            });
        let is_own = operation.is_some() && !facts.cyclic && !facts.in_parameter_cycle;
        let operation = match operation.filter(|_| is_own) {
            Some(operation) => operation,
            None if facts.stored && !facts.cyclic && !facts.in_parameter_cycle => {
                FeatureOperation::StoredGeometry {}
            }
            None => FeatureOperation::Native {
                kind: feature.kind.clone().into(),
                parameters: super::native_parameters(self.ctx, owned)?,
            },
        };
        let mut dependencies = DistinctMembers::default();
        let definition = if facts.in_parameter_cycle {
            FeatureDefinition::Operation(operation)
        } else {
            dependencies.extend(feature.dependencies.iter().cloned());
            if let (ReadOperation::Pattern(pattern), true) = (&feature.operation, is_own) {
                dependencies.extend(
                    pattern
                        .arena_seeds()
                        .iter()
                        .filter(|seed| {
                            !feature.dependencies.contains(seed)
                                && self
                                    .ordinals
                                    .get(seed)
                                    .is_some_and(|ordinal| *ordinal < feature.ordinal)
                        })
                        .cloned(),
                );
            }
            if feature.refine.is_none() && feature.fuzzy.is_none() {
                FeatureDefinition::Operation(operation)
            } else {
                FeatureDefinition::PostProcess {
                    operation,
                    refine: feature.refine.unwrap_or(false),
                    fuzzy_tolerance: match feature.fuzzy {
                        None | Some(ReadFuzzy::KernelDefault) => FuzzyTolerance::KernelDefault,
                        Some(ReadFuzzy::Automatic) => FuzzyTolerance::Automatic,
                        Some(ReadFuzzy::Explicit(value)) => FuzzyTolerance::Explicit(value),
                    },
                }
            }
        };
        let outputs = feature
            .outputs
            .iter()
            .filter(|output| self.bodies.contains(output.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        let copy = Feature {
            product_definition: None,
            id: feature.id.clone(),
            ordinal: feature.ordinal,
            name: Some(feature.name.clone()),
            suppressed: feature.suppressed,
            dependencies,
            source_properties: feature.state.clone(),
            source_tag: Some(feature.kind.clone()),
            source_text: None,
            source_content: FeatureContent::default(),
            evaluation: FeatureEvaluation::new(
                definition,
                DistinctMembers::try_from(outputs).map_err(CodecError::from)?,
            ),
            native_ref: Some(feature.object.clone()),
        };
        Ok((copy, is_own))
    }
}

#[cfg(test)]
mod tests;
