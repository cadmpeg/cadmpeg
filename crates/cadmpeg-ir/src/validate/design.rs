// SPDX-License-Identifier: Apache-2.0
//! Part 10 validation of the CADIR v11 design layer.
//!
//! The rules here are decided by reference lookup, counting, and in-IR
//! arithmetic over the design records, the current geometry, and the product
//! definitions. A rule about an operation's operands or names does not fire
//! on an `Unresolved` or `Native` operation.
//!
//! Every selection and construction of the design arenas is reached by a
//! typed walk of the record that holds it. A rule that reads a state checks
//! it only where the document stores it; an `Unread` selection, a `Native`
//! pick, and an operation whose operands are not stated are legal partial
//! statements that no rule about their operands checks.

mod caches;
pub(in crate::validate) mod configurations;
mod constructions;
mod containers;
mod dimensions;
pub(super) mod evaluations;
pub(super) mod expressions;
mod fit;
#[cfg(test)]
pub(crate) mod fixture;
mod folds;
mod frames;
pub(super) mod index;
mod joins;
mod linkage;
pub(super) mod matching;
mod materials;
mod membership;
mod names;
pub(super) mod ops;
mod overrides;
mod parameter_records;
#[cfg(test)]
mod parameter_tests;
mod parameters;
mod picked;
mod programs;
pub(super) mod records;
mod references;
pub(crate) mod resolved;
pub(super) mod selections;
mod sheet_metal;
mod sheets;
mod sketch_shape;
pub(super) mod states;
mod target_states;
pub(in crate::validate) mod tolerances;
mod walk;

#[cfg(test)]
mod tests;

use crate::report::check::Ruled;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::design::configuration::Overrides;
use crate::design::feature::{Feature, FeatureDefinition};
use crate::document::CadIr;
use crate::ids::ProductDefinitionId;
use crate::index::ModelIndex;
use crate::report::{
    check::{Check, Finding},
    Severity,
};

use super::record_finding;
use index::DesignIndex;
use matching::Matchers;
use records::MemberKey;
use walk::{BoundDimension, Collect, SelectionView};

use crate::design::construction::ConstructionView;
use crate::design::walk::{Reference, Walk};

/// The record that holds a walked selection or construction.
#[derive(Debug, Clone, Copy)]
enum Holder<'a> {
    /// A feature's definition and placement.
    Definition(&'a Feature),
    /// A sketch, sketch entity, sketch constraint, or parameter that a feature
    /// owns, by its identity, or a configuration or arrangement that holds a
    /// definition of the feature.
    Owned { feature: &'a str, record: &'a str },
    /// Any other design record, with the scope it names where it names one.
    Record {
        record: &'a str,
        scope: Option<&'a ProductDefinitionId>,
    },
}

impl<'a> Holder<'a> {
    /// The holding record's identity.
    fn record(self) -> &'a str {
        match self {
            Self::Definition(feature) => feature.id.as_str(),
            Self::Owned { record, .. } | Self::Record { record, .. } => record,
        }
    }

    /// The feature whose definition holds the record, where one does.
    fn feature(self) -> Option<&'a str> {
        match self {
            Self::Definition(feature) => Some(feature.id.as_str()),
            Self::Owned { feature, .. } => Some(feature),
            Self::Record { .. } => None,
        }
    }
}

/// The selections, constructions, and bound dimensions one design record
/// holds.
struct Held<'a> {
    holder: Holder<'a>,
    selections: Vec<SelectionView<'a>>,
    constructions: Vec<ConstructionView<'a>>,
    native_frames: Vec<&'a crate::design::construction::FrameValue>,
    dimensions: Vec<BoundDimension<'a>>,
    unread: Vec<&'static str>,
    repeated_keys: Vec<&'a str>,
}

/// Check the design layer of `ir` against part 10's scope-and-linkage,
/// container, position, evaluation, current-geometry, configuration,
/// parameter, expression, program, dimension, cache, name, selection, and
/// construction rules, and the rules of the feature vocabulary.
pub(super) fn check_design<'a>(
    ctx: &DecodeContext<'_>,
    records: std::sync::Arc<records::DesignRecords<'a>>,
    ids: &ModelIndex<'_>,
    matchers: &Matchers<'a>,
    findings: &mut Vec<Finding>,
) -> Result<DesignIndex<'a>, CodecError> {
    let ir = records.ir;
    let mut index = DesignIndex::with_records(records);
    if ir.design.is_empty() {
        linkage::check_scope(ir, findings);
        linkage::check_identities(ir, ids, findings);
        tolerances::check_definition_general_tolerances(ir, findings);
        if !ir.process.parameters.is_empty() {
            expressions::check_process_parameters(&index.records, findings);
        }
        return Ok(index);
    }
    let records = &index.records;
    linkage::check_linkage(records, ids, findings);
    containers::check_containers(records, findings);
    evaluations::check_evaluations(records, ctx.policy().limits.max_state_chain_depth, findings)?;
    evaluations::check_current_geometry(records, findings);
    resolved::check_resolved_states(ctx, records, ids, cadmpeg_core::parallelism(), findings)?;
    configurations::check_configurations(records, findings);
    ops::check_operations(records, findings);
    overrides::check(records, findings);
    target_states::check(ir, findings);
    parameter_records::check_parameter_records(records, findings);
    programs::check_programs(records, findings);
    expressions::check_expressions(ctx, records, findings)?;
    dimensions::check_dimensions(records, findings);
    tolerances::check_tolerances(records, findings);

    let _depth = ctx.enter_nested("IR design validation")?;
    let (held, dangling) = collect(ctx, ir, &index)?;
    caches::check_caches(&index.records, &held, findings);
    dimensions::check_bound_dimensions(&index.records, &held, findings);
    index.add_dependencies(&held);
    sheet_metal::check(&index, findings);
    selections::check_dependency_cycles(&index, findings);
    let states = matchers.states();
    states.check_read()?;
    membership::check(&index, states, findings);
    joins::check(&index, states, findings);
    names::check(ctx, &index, states, &held, findings)?;
    selections::check(ctx, &index, matchers, &held, ids.native_view(), findings)?;
    selections::check_template_inputs(&index.records, &held, findings);
    constructions::check(&index, &held, findings);
    ops::check_unread(&index.records, &held, findings);
    ops::check_native_keys(&held, findings);
    folds::check(&index, matchers, &held, findings);
    picked::check(&index, matchers, findings);
    sheets::check(&index, findings);
    materials::check(&index, matchers, findings);
    references::report(dangling, findings);
    Ok(index)
}

/// What each record holds, and each reference that names no record, with the
/// record that holds it.
type Walked<'a> = (Vec<Held<'a>>, Vec<(&'a str, Reference<'a>)>);

/// The walk of the design records.
struct Gather<'a, 'v> {
    ctx: &'v DecodeContext<'v>,
    resolver: references::Resolver<'a, 'v>,
    /// What each record holds.
    held: Vec<Held<'a>>,
    /// Each reference that names no record, with the record that holds it.
    dangling: Vec<(&'a str, Reference<'a>)>,
}

impl<'a> Gather<'a, '_> {
    /// Walks `record`, and notes each reference of it that names no record
    /// under `id`.
    fn walk(&mut self, id: &'a str, record: &'a impl Walk) -> Result<Collect<'a>, CodecError> {
        let mut into = Collect::default();
        record.walk(self.ctx, &mut into)?;
        let dangling = self.resolver.dangling(std::mem::take(&mut into.references));
        self.dangling
            .extend(dangling.into_iter().map(|reference| (id, reference)));
        Ok(into)
    }

    /// Walks `record`, and keeps what it holds under `holder`.
    fn add(&mut self, holder: Holder<'a>, record: &'a impl Walk) -> Result<(), CodecError> {
        let into = self.walk(holder.record(), record)?;
        if !into.selections.is_empty()
            || !into.constructions.is_empty()
            || !into.native_frames.is_empty()
            || !into.dimensions.is_empty()
            || !into.unread.is_empty()
            || !into.repeated_keys.is_empty()
        {
            self.held.push(Held {
                holder,
                selections: into.selections,
                constructions: into.constructions,
                native_frames: into.native_frames,
                dimensions: into.dimensions,
                unread: into.unread,
                repeated_keys: into.repeated_keys,
            });
        }
        Ok(())
    }
}

/// Walks every design record that can hold a selection, a construction, a
/// dimension, or a reference.
fn collect<'a>(
    ctx: &DecodeContext<'_>,
    ir: &'a CadIr,
    index: &DesignIndex<'a>,
) -> Result<Walked<'a>, CodecError> {
    let design = &ir.design;
    let mut gather = Gather {
        ctx,
        resolver: references::Resolver::new(&index.records),
        held: Vec::new(),
        dangling: Vec::new(),
    };
    let owned_by_sketch =
        |sketch: &'a str, record: &'a str| match index.records.sketches.get(sketch) {
            Some(sketch) => Holder::Owned {
                feature: sketch.owner.as_str(),
                record,
            },
            None => Holder::Record {
                record,
                scope: None,
            },
        };
    let owned_by_spatial =
        |sketch: &'a str, record: &'a str| match index.records.spatial_sketches.get(sketch) {
            Some(sketch) => Holder::Owned {
                feature: sketch.owner.as_str(),
                record,
            },
            None => Holder::Record {
                record,
                scope: None,
            },
        };
    for feature in &design.features {
        gather.add(Holder::Definition(feature), feature)?;
    }
    for sketch in &design.sketches {
        let holder = Holder::Owned {
            feature: sketch.owner.as_str(),
            record: sketch.id.as_str(),
        };
        gather.add(holder, sketch)?;
    }
    for sketch in &design.spatial_sketches {
        let holder = Holder::Owned {
            feature: sketch.owner.as_str(),
            record: sketch.id.as_str(),
        };
        gather.add(holder, sketch)?;
    }
    for entity in &design.sketch_entities {
        gather.add(
            owned_by_sketch(entity.sketch.as_str(), entity.id.as_str()),
            entity,
        )?;
    }
    for constraint in &design.sketch_constraints {
        gather.add(
            owned_by_sketch(constraint.sketch.as_str(), constraint.id.as_str()),
            constraint,
        )?;
    }
    for entity in &design.spatial_sketch_entities {
        gather.add(
            owned_by_spatial(entity.sketch.as_str(), entity.id.as_str()),
            entity,
        )?;
    }
    for constraint in &design.spatial_sketch_constraints {
        gather.add(
            owned_by_spatial(constraint.sketch.as_str(), constraint.id.as_str()),
            constraint,
        )?;
    }
    for parameter in &design.parameters {
        let holder = match &parameter.owner {
            Some(crate::design::parameter::ParameterOwner::Feature(feature)) => Holder::Owned {
                feature: feature.as_str(),
                record: parameter.id.as_str(),
            },
            _ => Holder::Record {
                record: parameter.id.as_str(),
                scope: Some(&parameter.scope),
            },
        };
        gather.add(holder, parameter)?;
    }
    for program in &design.programs {
        let holder = Holder::Record {
            record: program.id.as_str(),
            scope: Some(&program.scope),
        };
        gather.add(holder, program)?;
    }
    for rule in &design.sheet_metal_rules {
        let holder = Holder::Record {
            record: rule.id.as_str(),
            scope: Some(&rule.scope),
        };
        gather.add(holder, rule)?;
    }
    for configuration in &design.configurations {
        let holder = Holder::Record {
            record: configuration.id.as_str(),
            scope: Some(&configuration.scope),
        };
        gather.add(holder, configuration)?;
        for (feature, definition) in definitions(&configuration.overrides) {
            let record = configuration.id.as_str();
            gather.add(Holder::Owned { feature, record }, definition)?;
        }
    }
    for arrangement in &design.arrangements {
        let holder = Holder::Record {
            record: arrangement.id.as_str(),
            scope: Some(&arrangement.scope),
        };
        gather.add(holder, arrangement)?;
        for (feature, definition) in definitions(&arrangement.overrides) {
            let record = arrangement.id.as_str();
            gather.add(Holder::Owned { feature, record }, definition)?;
        }
    }
    for container in &design.containers {
        let id = container.id().as_str();
        let holder = Holder::Record {
            record: id,
            scope: index.scope_of(MemberKey::Container(id)),
        };
        gather.add(holder, container)?;
    }
    for scope in &design.scopes {
        let holder = Holder::Record {
            record: scope.definition.as_str(),
            scope: Some(&scope.definition),
        };
        gather.add(holder, scope)?;
    }
    for publication in &design.publications {
        gather.walk(publication.id.as_str(), publication)?;
    }
    Ok((gather.held, gather.dangling))
}

/// The definition of each feature that `overrides` state one of.
fn definitions(overrides: &Overrides) -> impl Iterator<Item = (&str, &FeatureDefinition)> {
    let states = overrides.features.iter();
    states.filter_map(|(feature, state)| Some((feature.as_str(), state.definition.as_ref()?)))
}

pub(super) fn error(findings: &mut Vec<Finding>, entity: &str, message: Ruled<'_>) {
    record_finding(
        findings,
        Check::Design,
        Severity::Error,
        Some(entity),
        message,
    );
}

fn warning(findings: &mut Vec<Finding>, entity: &str, message: Ruled<'_>) {
    super::record_finding(
        findings,
        Check::Design,
        Severity::Warning,
        Some(entity),
        message,
    );
}
